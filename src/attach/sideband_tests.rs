//! Wire and state-machine tests for the v2 sideband (`surfaces`, `image_upload`): round trips,
//! size caps, malformed/oversize rejection, per-client diffing, media rate limiting, upload
//! assembly. The connection/plane level lives in `sideband_route_tests`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::frame::{decode_one, encode_frame, Direction, MsgType};
use super::limits::*;
use super::msg::*;
use super::sideband::*;
use crate::clipboard_image::{ImageLimits, MemBudget};
use crate::ui::pixel_canvas::base64_encode;

fn surf(id: u32, rev: u64, px: u16, col: u16) -> HostSurface {
    HostSurface { id, rev, col, row: 1, cols: 4, rows: 2, px_w: px, px_h: px, rgba: Arc::new(vec![(id as u8).wrapping_add(rev as u8); usize::from(px) * usize::from(px) * 4]) }
}

fn set(items: Vec<HostSurface>) -> SurfaceSet {
    SurfaceSet { cols: 80, rows: 24, items }
}

fn items_of(m: &HostMsg) -> &[SurfaceItem] {
    match m {
        HostMsg::Surfaces { items, .. } => items,
        other => panic!("{other:?}"),
    }
}

// ---- wire -----------------------------------------------------------------------------------

#[test]
fn surfaces_and_image_chunk_round_trip_and_are_stamped_v2() {
    let it = SurfaceItem { id: 7, rev: 3, col: 1, row: 2, cols: 4, rows: 2, px_w: 2, px_h: 2, data_b64: Some(base64_encode(&[9u8; 16])) };
    let m = HostMsg::Surfaces { screen_cols: 80, screen_rows: 24, items: vec![it.clone()] };
    let bytes = m.encode().unwrap();
    let (f, used) = decode_one(&bytes, MAX_ATTACH_FRAME_BYTES).unwrap().unwrap();
    assert_eq!((used, f.proto_version, f.type_code), (bytes.len(), 2, MsgType::Surfaces as u8));
    assert_eq!(HostMsg::decode(&f).unwrap(), m);
    let no_data = SurfaceItem { data_b64: None, ..it };
    assert!(!serde_json::to_string(&no_data).unwrap().contains("data_b64"), "an unchanged surface carries no pixels");

    let c = ClientMsg::ImageChunk { id: 5, seq: 0, total: Some(10), last: false, data_b64: base64_encode(b"hello") };
    let bytes = c.encode().unwrap();
    let (f, _) = decode_one(&bytes, MAX_CLIENT_FRAME_BYTES).unwrap().unwrap();
    assert_eq!((f.proto_version, f.type_code), (2, MsgType::ImageChunk as u8));
    assert_eq!(ClientMsg::decode(&f).unwrap(), c);
}

#[test]
fn v2_sideband_frames_under_a_v1_header_are_unknown_messages() {
    let mut payload = serde_json::to_vec(&ClientMsg::ImageChunk { id: 1, seq: 0, total: Some(1), last: true, data_b64: "AA==".into() }).unwrap();
    let f = super::frame::Frame { proto_version: 1, type_code: MsgType::ImageChunk as u8, flags: 0, payload: std::mem::take(&mut payload) };
    assert!(matches!(ClientMsg::decode(&f), Err(MsgError::UnknownType(_))));
    let f = super::frame::Frame { proto_version: 1, type_code: MsgType::Surfaces as u8, flags: 0, payload: br#"{"t":"surfaces","screen_cols":1,"screen_rows":1,"items":[]}"#.to_vec() };
    assert!(matches!(HostMsg::decode(&f), Err(MsgError::UnknownType(_))));
}

#[test]
fn oversize_and_malformed_image_chunks_are_rejected_at_decode() {
    let too_long = ClientMsg::ImageChunk { id: 1, seq: 1, total: None, last: false, data_b64: "A".repeat(MAX_IMAGE_CHUNK_B64_LEN + 4) };
    assert!(too_long.validate().is_err());
    // The 64 KiB client frame cap trips before decoding when a chunk is even bigger.
    let huge = serde_json::to_vec(&serde_json::json!({"t":"image_chunk","id":1,"seq":0,"total":1,"last":true,"data_b64":"A".repeat(MAX_CLIENT_FRAME_BYTES)})).unwrap();
    assert!(encode_frame(MsgType::ImageChunk as u8, 0, &huge, Direction::ClientToHost).is_err());
    let too_big_total = ClientMsg::ImageChunk { id: 1, seq: 0, total: Some(MAX_IMAGE_UPLOAD_CEILING + 1), last: false, data_b64: "AA==".into() };
    assert!(too_big_total.validate().is_err());
    for bad in [r#"{"t":"image_chunk","id":1}"#, r#"{"t":"image_chunk","id":"x","seq":0,"data_b64":"AA=="}"#, r#"{"t":"image_chunk","id":1,"seq":-1,"data_b64":"AA=="}"#] {
        let f = super::frame::Frame { proto_version: 2, type_code: MsgType::ImageChunk as u8, flags: 0, payload: bad.as_bytes().to_vec() };
        assert!(ClientMsg::decode(&f).is_err(), "{bad}");
    }
    // A full-size chunk (32 KiB raw) fits the client frame cap with room to spare.
    let full = ClientMsg::ImageChunk { id: 1, seq: 9, total: None, last: false, data_b64: base64_encode(&vec![0xAB; MAX_IMAGE_CHUNK_BYTES]) };
    assert!(full.validate().is_ok() && full.encode().is_ok());
}

#[test]
fn surface_validation_enforces_geometry_counts_and_sizes() {
    let ok = SurfaceItem { id: 1, rev: 1, col: 0, row: 0, cols: 80, rows: 24, px_w: 512, px_h: 512, data_b64: None };
    assert!(validate_surfaces(80, 24, std::slice::from_ref(&ok)).is_ok());
    for bad in [
        SurfaceItem { cols: 0, ..ok.clone() },
        SurfaceItem { col: 1, ..ok.clone() },
        SurfaceItem { px_w: 0, ..ok.clone() },
        SurfaceItem { px_w: 513, ..ok.clone() },
        SurfaceItem { px_w: MAX_SURFACE_PX + 1, px_h: 1, ..ok.clone() },
        SurfaceItem { data_b64: Some("A".repeat(512 * 512 * 4 / 3 * 4 + 8)), ..ok.clone() },
    ] {
        assert!(validate_surfaces(80, 24, &[bad]).is_err());
    }
    let many: Vec<SurfaceItem> = (0..=MAX_SURFACES as u32).map(|i| SurfaceItem { id: i, ..ok.clone() }).collect();
    assert!(validate_surfaces(80, 24, &many).is_err(), "count cap");
    assert!(validate_surfaces(80, 24, &[ok.clone(), ok.clone()]).is_err(), "duplicate id");
    // Decoded length must match the declared pixel size exactly.
    let short = SurfaceItem { px_w: 2, px_h: 2, data_b64: Some(base64_encode(&[1u8; 15])), ..ok.clone() };
    assert!(short.decode_rgba().is_err());
    let exact = SurfaceItem { px_w: 2, px_h: 2, data_b64: Some(base64_encode(&[1u8; 16])), ..ok };
    assert_eq!(exact.decode_rgba().unwrap().map(|v| v.len()), Some(16));
}

#[test]
fn gui_pixels_caps_accept_a_4k_2x_pane_and_reject_past_the_boundary() {
    let g = SurfaceLimits::GUI;
    let at = |id: u32, px_w: u16, px_h: u16| SurfaceItem { id, rev: 1, col: 0, row: 0, cols: 80, rows: 24, px_w, px_h, data_b64: None };
    let full_4k = at(1, 3840, 2160);
    assert!(validate_surfaces(80, 24, std::slice::from_ref(&full_4k)).is_err(), "base caps refuse it");
    assert!(validate_surfaces_with(80, 24, std::slice::from_ref(&full_4k), &g).is_ok(), "GUI caps take a 4K-at-2x pane");
    // Exactly the byte cap (4096x2048x4 = 32 MiB) passes; one more row or one more column fails.
    assert!(validate_surfaces_with(80, 24, &[at(1, 4096, 2048)], &g).is_ok());
    assert!(validate_surfaces_with(80, 24, &[at(1, 4096, 2049)], &g).is_err(), "bytes over the cap");
    assert!(validate_surfaces_with(80, 24, &[at(1, MAX_GUI_SURFACE_PX + 1, 1)], &g).is_err(), "side over the cap");
    // Total referenced bytes: two full surfaces are fine, a third is refused.
    let two = [at(1, 4096, 2048), at(2, 4096, 2048)];
    assert!(validate_surfaces_with(80, 24, &two, &g).is_ok());
    assert!(validate_surfaces_with(80, 24, &[at(1, 4096, 2048), at(2, 4096, 2048), at(3, 1, 1)], &g).is_err(), "held total");
    // Carried bytes per frame: one full surface, not two.
    let carried = |id| SurfaceItem { data_b64: Some(String::new()), ..at(id, 4096, 2048) };
    assert!(validate_surfaces_with(80, 24, &[carried(1), two[1].clone()], &g).is_ok());
    assert!(validate_surfaces_with(80, 24, &[carried(1), carried(2)], &g).is_err(), "frame size");
    // Decoding: a 600x600 pane (1.4 MB) only under the GUI caps.
    let mid = SurfaceItem { data_b64: Some(base64_encode(&vec![7u8; 600 * 600 * 4])), ..at(1, 600, 600) };
    assert!(mid.decode_rgba().is_err());
    assert_eq!(mid.decode_rgba_with(&g).unwrap().map(|v| v.len()), Some(600 * 600 * 4));
}

#[test]
fn gui_sync_carries_full_size_scenes_that_base_clients_never_get() {
    let t = Instant::now();
    let px = 2048u16; // 16 MiB: past the base per-surface cap and its 4 MiB burst
    let big = SurfaceSet { cols: 80, rows: 24, items: vec![HostSurface { id: 1, rev: 1, col: 0, row: 0, cols: 80, rows: 24, px_w: px, px_h: px, rgba: Arc::new(vec![9; usize::from(px) * usize::from(px) * 4]) }] };
    assert!(SurfaceSync::new().next(Some(&big), t).is_none(), "base: left out, never sent invalid");
    let m = SurfaceSync::with_limits(SurfaceLimits::GUI).next(Some(&big), t).unwrap();
    assert!(items_of(&m)[0].data_b64.is_some());
    let HostMsg::Surfaces { screen_cols, screen_rows, items } = &m else { unreachable!() };
    assert!(validate_surfaces_with(*screen_cols, *screen_rows, items, &SurfaceLimits::GUI).is_ok());
    assert!(validate_surfaces(*screen_cols, *screen_rows, items).is_err(), "a base client would refuse it");
    let len = m.encode_with_max(SurfaceLimits::GUI.frame_bytes).unwrap().len();
    assert!(len > MAX_ATTACH_FRAME_BYTES && len < SurfaceLimits::GUI.frame_bytes, "{len}");
}

// ---- per-client diff ------------------------------------------------------------------------

#[test]
fn sync_sends_pixels_once_then_only_geometry_and_removals() {
    let mut s = SurfaceSync::new();
    let t = Instant::now();
    assert!(s.next(None, t).is_none(), "nothing to say before anything exists");
    let a = set(vec![surf(1, 1, 4, 0)]);
    let m = s.next(Some(&a), t).unwrap();
    assert_eq!(items_of(&m).len(), 1);
    assert!(items_of(&m)[0].data_b64.is_some());
    assert!(s.next(Some(&a), t).is_none(), "unchanged: silent");
    let moved = set(vec![surf(1, 1, 4, 9)]);
    let m = s.next(Some(&moved), t).unwrap();
    assert!(items_of(&m)[0].data_b64.is_none() && items_of(&m)[0].col == 9, "moving never resends pixels");
    let newpix = set(vec![surf(1, 2, 4, 9)]);
    assert!(items_of(&s.next(Some(&newpix), t).unwrap())[0].data_b64.is_some());
    let gone = s.next(None, t).unwrap();
    assert!(items_of(&gone).is_empty(), "removal is an empty list");
    assert!(s.next(None, t).is_none());
    // A client whose queued frames were dropped is resent everything.
    s.next(Some(&newpix), t).unwrap();
    s.reset();
    assert!(items_of(&s.next(Some(&newpix), t).unwrap())[0].data_b64.is_some());
}

#[test]
fn sync_respects_the_per_frame_and_per_second_byte_budgets() {
    let t = Instant::now();
    // 512x512 = 1 MiB each: two fit one 2 MiB frame, the third waits for the next call.
    let big: Vec<HostSurface> = (1..=3).map(|i| surf(i, 1, 512, 0)).collect();
    let all = set(big);
    let mut s = SurfaceSync::new();
    let first = s.next(Some(&all), t).unwrap();
    let carried = items_of(&first).iter().filter(|i| i.data_b64.is_some()).count();
    assert_eq!(carried, 2, "frame cap");
    assert_eq!(items_of(&first).len(), 2, "an item with no pixels at the client yet is not listed");
    let second = s.next(Some(&all), t).unwrap();
    assert_eq!(items_of(&second).iter().filter(|i| i.data_b64.is_some()).count(), 1);
    // Rate: a 2 MiB-per-frame stream of fresh revisions drains the 4 MiB burst, then waits.
    let mut s = SurfaceSync::new();
    let mut sent = 0usize;
    for rev in 0..20u64 {
        let one = set(vec![surf(1, rev + 1, 512, 0), surf(2, rev + 1, 512, 0)]);
        if let Some(m) = s.next(Some(&one), t) {
            sent += items_of(&m).iter().filter(|i| i.data_b64.is_some()).count() * 1024 * 1024;
        }
    }
    assert!(sent <= SURFACE_BURST_BYTES + 2 * 1024 * 1024, "burst cap holds without time passing: {sent}");
    let later = t + Duration::from_secs(2);
    let one = set(vec![surf(1, 99, 512, 0)]);
    let m = s.next(Some(&one), later).unwrap();
    assert!(items_of(&m)[0].data_b64.is_some(), "tokens refill with time");
    // The encoded frame stays under the host frame cap.
    let worst = set(vec![surf(1, 1, 512, 0), surf(2, 1, 512, 0)]);
    assert!(SurfaceSync::new().next(Some(&worst), t).unwrap().encode().unwrap().len() < MAX_ATTACH_FRAME_BYTES);
}

#[test]
fn tracker_rate_limits_media_and_dedupes_unchanged_sources() {
    use std::cell::Cell;
    let t = Instant::now();
    let calls = Cell::new(0u32);
    let cand = |src_key: u64, media: bool, px: u8| Candidate {
        id: 9,
        col: 1,
        row: 1,
        cols: 4,
        rows: 2,
        src_key,
        media,
        pixels: Box::new({
            let calls = &calls;
            move || {
                calls.set(calls.get() + 1);
                Some((2, 2, vec![px; 16]))
            }
        }),
    };
    let mut tr = SurfaceTracker::default();
    let s1 = tr.build(80, 24, vec![cand(1, true, 1)], t);
    assert_eq!((s1.items.len(), calls.get()), (1, 1));
    let s2 = tr.build(80, 24, vec![cand(1, true, 1)], t + Duration::from_millis(20));
    assert_eq!((s2.items[0].rev, calls.get()), (s1.items[0].rev, 1), "same source: pixels are not rebuilt");
    // New pixels inside the minimum interval keep the old ones; after it they update.
    let s3 = tr.build(80, 24, vec![cand(2, true, 2)], t + Duration::from_millis(50));
    assert_eq!((s3.items[0].rev, calls.get()), (s1.items[0].rev, 1), "media inside the interval: old pixels, no rebuild");
    let s4 = tr.build(80, 24, vec![cand(2, true, 2)], t + SURFACE_MIN_INTERVAL + Duration::from_millis(1));
    assert_ne!(s4.items[0].rev, s1.items[0].rev);
    assert_eq!(calls.get(), 2);
    // Non-media (a sixel/kitty graphic) is never throttled; invalid pixel buffers are dropped.
    let mut tr = SurfaceTracker::default();
    tr.build(80, 24, vec![cand(1, false, 1)], t);
    let fast = tr.build(80, 24, vec![cand(2, false, 2)], t + Duration::from_millis(1));
    assert_ne!(fast.items[0].rev, 0);
    let bad = Candidate { id: 3, col: 0, row: 0, cols: 1, rows: 1, src_key: 5, media: false, pixels: Box::new(|| Some((2, 2, vec![0; 3]))) };
    let oversize = Candidate { id: 4, col: 0, row: 0, cols: 1, rows: 1, src_key: 6, media: false, pixels: Box::new(|| Some((513, 513, vec![0; 513 * 513 * 4]))) };
    assert!(tr.build(80, 24, vec![bad, oversize], t).items.is_empty());
    // Duplicate ids and the count cap.
    let many: Vec<Candidate> = (0..40u32).map(|i| Candidate { id: i % 30, col: 0, row: 0, cols: 1, rows: 1, src_key: u64::from(i), media: false, pixels: Box::new(|| Some((1, 1, vec![0; 4]))) }).collect();
    let out = tr.build(80, 24, many, t);
    assert!(out.items.len() <= MAX_SURFACES);
    let mut ids: Vec<u32> = out.items.iter().map(|i| i.id).collect();
    ids.dedup();
    assert_eq!(ids.len(), out.items.len());
}

// ---- upload assembly ------------------------------------------------------------------------

fn lim() -> ImageLimits {
    ImageLimits::default()
}

fn feed(u: &mut UploadState, id: u64, seq: u32, total: Option<u64>, last: bool, data: &[u8], t: Instant) -> UploadStep {
    u.chunk(id, seq, total, last, &base64_encode(data), &lim(), t)
}

#[test]
fn upload_assembles_sequential_chunks_and_releases_its_memory_hold() {
    let t = Instant::now();
    let budget = Arc::new(MemBudget::default());
    let mut u = UploadState::with_budget(budget.clone());
    assert!(matches!(feed(&mut u, 1, 0, Some(6), false, b"abc", t), UploadStep::Pending));
    assert!((u.active(), budget.used()) == (true, 6), "the declared size is reserved before bytes are buffered");
    let UploadStep::Done(img) = feed(&mut u, 1, 1, None, true, b"def", t) else { panic!("not done") };
    assert_eq!(img.bytes, b"abcdef");
    assert!(!u.active());
    assert_eq!(budget.used(), 6, "the finished image still holds its share until it is stored");
    drop(img);
    assert_eq!(budget.used(), 0, "hold released on drop");
}

#[test]
fn upload_refuses_oversize_misordered_overlong_short_and_stale() {
    let t = Instant::now();
    let mut u = UploadState::default();
    let limit = lim().max_image_bytes as u64;
    assert!(matches!(feed(&mut u, 1, 0, Some(limit + 1), false, b"x", t), UploadStep::Refused(ErrorCode::LimitExceeded, _)), "declared size over the cap");
    assert!(!u.active(), "nothing buffered or reserved for a refused upload");
    assert!(matches!(feed(&mut u, 1, 0, None, false, b"x", t), UploadStep::Refused(ErrorCode::BadRequest, _)), "first chunk needs a total");
    assert!(matches!(feed(&mut u, 1, 0, Some(0), false, b"x", t), UploadStep::Refused(..)));
    assert!(matches!(feed(&mut u, 1, 1, None, false, b"x", t), UploadStep::Refused(ErrorCode::BadRequest, _)), "no upload in progress");
    feed(&mut u, 2, 0, Some(10), false, b"abc", t);
    assert!(matches!(feed(&mut u, 2, 2, None, false, b"x", t), UploadStep::Refused(ErrorCode::BadRequest, _)), "skipped seq");
    assert!(!u.active());
    feed(&mut u, 3, 0, Some(4), false, b"abc", t);
    assert!(matches!(feed(&mut u, 9, 1, None, true, b"d", t), UploadStep::Refused(..)), "other id");
    feed(&mut u, 4, 0, Some(4), false, b"abc", t);
    assert!(matches!(feed(&mut u, 4, 1, None, false, b"de", t), UploadStep::Refused(ErrorCode::LimitExceeded, _)), "more bytes than declared");
    feed(&mut u, 5, 0, Some(10), false, b"abc", t);
    assert!(matches!(feed(&mut u, 5, 1, None, true, b"d", t), UploadStep::Refused(ErrorCode::BadRequest, _)), "last chunk but short");
    feed(&mut u, 6, 0, Some(10), false, b"abc", t);
    let late = t + IMAGE_UPLOAD_STALE + Duration::from_secs(1);
    assert!(matches!(feed(&mut u, 6, 1, None, false, b"d", late), UploadStep::Refused(ErrorCode::BadRequest, _)), "stale upload dropped");
    assert!(matches!(u.chunk(7, 0, Some(4), false, "!!!!", &lim(), t), UploadStep::Refused(ErrorCode::BadRequest, _)), "bad base64");
    let oversized_chunk = base64_encode(&vec![0u8; MAX_IMAGE_CHUNK_BYTES + 3]);
    assert!(matches!(u.chunk(8, 0, Some(100_000), false, &oversized_chunk, &lim(), t), UploadStep::Refused(..)), "chunk over the chunk cap");
}

#[test]
fn memory_budget_is_shared_so_a_second_big_upload_is_busy() {
    let t = Instant::now();
    let l = ImageLimits { max_image_bytes: 20, max_memory_bytes: 30, ..ImageLimits::default() };
    let budget = Arc::new(MemBudget::default());
    let (mut a, mut b) = (UploadState::with_budget(budget.clone()), UploadState::with_budget(budget));
    let step = |u: &mut UploadState, id| u.chunk(id, 0, Some(20), false, &base64_encode(b"abc"), &l, t);
    assert!(matches!(step(&mut a, 1), UploadStep::Pending));
    assert!(matches!(step(&mut b, 2), UploadStep::Refused(ErrorCode::RateLimited, _)), "20 + 20 > 30");
    a.cancel();
    assert!(matches!(step(&mut b, 2), UploadStep::Pending), "released on cancel");
}
