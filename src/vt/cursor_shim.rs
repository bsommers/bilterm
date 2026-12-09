//! Cursor-movement CSIs that `vt100-ctt` silently ignores, lowered to ones it implements.
//!
//! Root cause of the "repeated tail" garble (agy / Gemini CLI input box, 2026-12-06): the
//! charmbracelet `ultraviolet` renderer picks the cheapest cursor move, which for a jump back of
//! 34 columns is `CSI 5 Z` (CBT, five tab stops back). `vt100-ctt` has no CBT, so the cursor stayed
//! after the freshly written text and every later write landed one tail-length to the right.
//! The same renderer family also uses CHT (`I`), HPA (`` ` ``), HPR (`a`), VPR (`e`) and REP (`b`),
//! all missing from the engine. Input is whole sequences (the framer withholds partial ones).

/// Most characters one `REP` may emit (the clamp keeps a hostile count bounded).
const MAX_REP: usize = 4096;

/// Final bytes handled here (plain CSI, numeric params only).
fn is_shim_final(b: u8) -> bool {
    matches!(b, b'Z' | b'I' | b'`' | b'a' | b'e' | b'b')
}

/// A parameterless-or-numeric CSI at `bytes[i..]` with a shim final: `(end, final, first param)`.
fn match_shim_csi(bytes: &[u8], i: usize) -> Option<(usize, u8, u16)> {
    if bytes.get(i) != Some(&0x1b) || bytes.get(i + 1) != Some(&b'[') {
        return None;
    }
    let mut j = i + 2;
    while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b';') {
        j += 1;
    }
    let fin = *bytes.get(j)?;
    if !is_shim_final(fin) {
        return None;
    }
    let first = &bytes[i + 2..j];
    let first = first.split(|&b| b == b';').next().unwrap_or(&[]);
    let n = std::str::from_utf8(first)
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0)
        .max(1);
    Some((j + 1, fin, n))
}

/// Column after `n` backward tab stops (fixed 8-column stops, as `vt100-ctt` uses for HT).
fn cbt_target(col: u16, n: u16) -> u16 {
    let mut c = col;
    for _ in 0..n {
        if c == 0 {
            break;
        }
        c = ((c - 1) / 8) * 8;
    }
    c
}

/// Bytes the engine understands that do what the shim sequence means at the current state.
fn lower(screen: &vt100_ctt::Screen, fin: u8, n: u16) -> Vec<u8> {
    match fin {
        b'`' => format!("\x1b[{n}G").into_bytes(),
        b'a' => format!("\x1b[{n}C").into_bytes(),
        b'e' => format!("\x1b[{n}B").into_bytes(),
        b'I' => vec![b'\t'; usize::from(n.min(screen.size().1))],
        b'Z' => {
            let (_, cols) = screen.size();
            let (_, col) = screen.cursor_position();
            let col = col.min(cols.saturating_sub(1));
            format!("\x1b[{}G", cbt_target(col, n) + 1).into_bytes()
        }
        b'b' => {
            // Repeat the graphic character left of the cursor (skip a wide glyph's spacer).
            let (row, col) = screen.cursor_position();
            let mut c = col;
            let mut ch = None;
            while c > 0 && ch.is_none() {
                c -= 1;
                match screen.cell(row, c) {
                    Some(cell) if cell.is_wide_continuation() => continue,
                    Some(cell) if cell.has_contents() => ch = Some(cell.contents().to_string()),
                    _ => break,
                }
            }
            ch.map(|s| s.repeat(usize::from(n).min(MAX_REP)).into_bytes())
                .unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

/// Feeds `bytes` to `parser`, lowering the shim sequences on the way. Returns the bytes the engine
/// actually consumed (so a later replay of the stream log reproduces the same grid).
pub(super) fn process_with_cursor_shims(
    parser: &mut vt100_ctt::Parser,
    bytes: &[u8],
) -> Option<Vec<u8>> {
    let mut i = bytes.iter().position(|&b| b == 0x1b)?;
    let mut fed_upto = 0;
    let mut out: Option<Vec<u8>> = None;
    while i < bytes.len() {
        if let Some((end, fin, n)) = match_shim_csi(bytes, i) {
            parser.process(&bytes[fed_upto..i]);
            let lowered = lower(parser.screen(), fin, n);
            parser.process(&lowered);
            let o = out.get_or_insert_with(|| Vec::with_capacity(bytes.len()));
            o.extend_from_slice(&bytes[fed_upto..i]);
            o.extend_from_slice(&lowered);
            fed_upto = end;
            i = end;
        } else {
            i += 1;
        }
    }
    let mut o = out?;
    parser.process(&bytes[fed_upto..]);
    o.extend_from_slice(&bytes[fed_upto..]);
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cbt_targets_previous_eight_column_stops() {
        assert_eq!(cbt_target(58, 5), 24);
        assert_eq!(cbt_target(16, 1), 8);
        assert_eq!(cbt_target(17, 1), 16);
        assert_eq!(cbt_target(3, 9), 0);
        assert_eq!(cbt_target(0, 1), 0);
    }

    #[test]
    fn bytes_without_shim_sequences_are_left_to_the_caller() {
        let mut p = vt100_ctt::Parser::new(4, 20, 0);
        assert!(process_with_cursor_shims(&mut p, b"abc\x1b[2D\x1b[?25l").is_none());
        assert_eq!(
            p.screen().cursor_position(),
            (0, 0),
            "nothing fed when no shim sequence matched"
        );
    }
}
