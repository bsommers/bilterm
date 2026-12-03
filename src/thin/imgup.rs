//! Client-side image paste (thin-client plan PR 9, section 2.6): the thin client has the desktop
//! clipboard, the background host usually does not. On a plain `Ctrl+V` this reads an image off the
//! local clipboard (the same bounded shell-out the in-process paste uses), and uploads it to the
//! host in `ImageChunk`s; the host stores it privately and pastes the path into the focused pane.
//! No persistence beyond the host's existing store policy (LRU 256 MiB, swept at start).

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};

use crate::attach::limits::{MAX_IMAGE_CHUNK_BYTES, MAX_IMAGE_UPLOAD_CEILING};
use crate::attach::msg::ClientMsg;
use crate::clipboard::ClipboardMimeProbe;
use crate::clipboard_image::{ImageError, ImageLimits, ImageSource, ShellImageSource};
use crate::ui::pixel_canvas::base64_encode;

/// What a clipboard probe found.
#[derive(Debug, PartialEq, Eq)]
pub enum Capture {
    Image(Vec<u8>),
    /// No image (or no tool/desktop to ask): the key goes to the host as an ordinary `Ctrl+V`.
    NoImage,
    /// An image is there but unusable; swallow the key and tell the user why.
    Refused(String),
}

/// A plain `Ctrl+V` key press (the chord in-process smart paste uses).
pub fn is_plain_ctrl_v(ev: &Event) -> bool {
    matches!(ev, Event::Key(k) if k.kind == KeyEventKind::Press && k.modifiers == KeyModifiers::CONTROL && matches!(k.code, KeyCode::Char('v' | 'V' | '\x16')))
}

/// Reads the local clipboard image through `source`, bounded by `limits` (blocking: run it off the event loop).
pub fn capture_with(mime: ClipboardMimeProbe, source: &dyn ImageSource, limits: &ImageLimits) -> Capture {
    let ClipboardMimeProbe::Media { mime, .. } = mime else { return Capture::NoImage };
    if !mime.starts_with("image/") {
        return Capture::NoImage;
    }
    match source.read(limits) {
        Ok(bytes) => Capture::Image(bytes),
        Err(ImageError::TooLarge) => Capture::Refused(ImageError::TooLarge.to_string()),
        Err(_) => Capture::NoImage,
    }
}

/// [`capture_with`] against this machine's clipboard.
pub fn capture(limits: &ImageLimits) -> Capture {
    capture_with(crate::clipboard::probe_system_clipboard_mime(), &ShellImageSource::system(), limits)
}

/// Cuts one image into wire chunks, one message per [`Uploader::next_msg`].
pub struct Uploader {
    id: u64,
    bytes: Vec<u8>,
    off: usize,
    seq: u32,
}

impl Uploader {
    /// `None` for an empty image or one above the wire ceiling (the host would refuse it).
    pub fn new(id: u64, bytes: Vec<u8>) -> Option<Self> {
        (!bytes.is_empty() && bytes.len() as u64 <= MAX_IMAGE_UPLOAD_CEILING).then_some(Self { id, bytes, off: 0, seq: 0 })
    }

    pub fn next_msg(&mut self) -> Option<ClientMsg> {
        if self.off >= self.bytes.len() {
            return None;
        }
        let end = (self.off + MAX_IMAGE_CHUNK_BYTES).min(self.bytes.len());
        let msg = ClientMsg::ImageChunk {
            id: self.id,
            seq: self.seq,
            total: (self.seq == 0).then_some(self.bytes.len() as u64),
            last: end == self.bytes.len(),
            data_b64: base64_encode(&self.bytes[self.off..end]),
        };
        self.off = end;
        self.seq += 1;
        Some(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard_image::ImageLimits;
    use crossterm::event::{KeyEvent, KeyEventState};

    struct Fixed(Result<Vec<u8>, ImageError>);
    impl ImageSource for Fixed {
        fn read(&self, _: &ImageLimits) -> Result<Vec<u8>, ImageError> {
            self.0.clone()
        }
    }

    fn key(code: KeyCode, mods: KeyModifiers, kind: KeyEventKind) -> Event {
        Event::Key(KeyEvent { code, modifiers: mods, kind, state: KeyEventState::NONE })
    }

    #[test]
    fn only_a_plain_ctrl_v_press_triggers_capture() {
        assert!(is_plain_ctrl_v(&key(KeyCode::Char('v'), KeyModifiers::CONTROL, KeyEventKind::Press)));
        assert!(!is_plain_ctrl_v(&key(KeyCode::Char('v'), KeyModifiers::CONTROL | KeyModifiers::SHIFT, KeyEventKind::Press)));
        assert!(!is_plain_ctrl_v(&key(KeyCode::Char('v'), KeyModifiers::CONTROL, KeyEventKind::Release)));
        assert!(!is_plain_ctrl_v(&key(KeyCode::Char('v'), KeyModifiers::NONE, KeyEventKind::Press)));
        assert!(!is_plain_ctrl_v(&Event::FocusGained));
    }

    #[test]
    fn capture_maps_probe_and_source_outcomes() {
        let l = ImageLimits::default();
        let png = ClipboardMimeProbe::Media { mime: "image/png".into(), bytes_len: 0 };
        assert_eq!(capture_with(png.clone(), &Fixed(Ok(vec![1, 2])), &l), Capture::Image(vec![1, 2]));
        assert_eq!(capture_with(ClipboardMimeProbe::Text, &Fixed(Ok(vec![1])), &l), Capture::NoImage);
        assert_eq!(capture_with(ClipboardMimeProbe::Media { mime: "audio/wav".into(), bytes_len: 0 }, &Fixed(Ok(vec![1])), &l), Capture::NoImage);
        assert_eq!(capture_with(png.clone(), &Fixed(Err(ImageError::NoImage)), &l), Capture::NoImage);
        assert_eq!(capture_with(png.clone(), &Fixed(Err(ImageError::Timeout)), &l), Capture::NoImage);
        assert!(matches!(capture_with(png, &Fixed(Err(ImageError::TooLarge)), &l), Capture::Refused(m) if m.contains("size limit")));
    }

    #[test]
    fn uploader_chunks_in_order_with_total_first_and_last_flag() {
        let data: Vec<u8> = (0..(MAX_IMAGE_CHUNK_BYTES * 2 + 5)).map(|i| i as u8).collect();
        let mut up = Uploader::new(9, data.clone()).unwrap();
        let mut got = Vec::new();
        let mut seqs = Vec::new();
        while let Some(ClientMsg::ImageChunk { id, seq, total, last, data_b64 }) = up.next_msg() {
            assert_eq!(id, 9);
            assert_eq!(total.is_some(), seq == 0);
            if seq == 0 {
                assert_eq!(total, Some(data.len() as u64));
            }
            got.extend(crate::attach::input::decode_b64_capped(&data_b64, MAX_IMAGE_CHUNK_BYTES).unwrap());
            seqs.push((seq, last));
            assert!(ClientMsg::ImageChunk { id, seq, total, last, data_b64 }.encode().is_ok(), "fits the client frame cap");
        }
        assert_eq!(got, data);
        assert_eq!(seqs, [(0, false), (1, false), (2, true)]);
        assert!(Uploader::new(1, vec![]).is_none());
    }
}
