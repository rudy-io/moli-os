//! Reading the end of a line-oriented file without loading the rest: logs
//! (journal, automation runs, assistant exchanges) keep megabytes on disk
//! of which a process only needs the last lines.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

/// The last `n` lines of a file, read from its end.
pub fn last_lines(path: &Path, n: usize) -> io::Result<String> {
    let mut file = File::open(path)?;
    let start = tail_start(&mut file, n)?;
    file.seek(SeekFrom::Start(start))?;
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(text)
}

/// Offset where the last `n` lines of the file begin (0 if it has fewer),
/// found by reading backwards in small blocks. A final newline ends the
/// last line, it does not start an empty one.
pub fn tail_start(file: &mut File, n: usize) -> io::Result<u64> {
    const BLOCK: usize = 64 * 1024;
    let len = file.seek(SeekFrom::End(0))?;
    if n == 0 {
        return Ok(len);
    }
    let mut end = len;
    let mut buf = vec![0u8; BLOCK];
    let mut newlines = 0usize;
    let mut skip_final = true;
    while end > 0 {
        let start = end.saturating_sub(BLOCK as u64);
        #[allow(clippy::cast_possible_truncation)]
        let chunk = &mut buf[..(end - start) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(chunk)?;
        for (i, &b) in chunk.iter().enumerate().rev() {
            if b != b'\n' {
                skip_final = false;
                continue;
            }
            if skip_final {
                skip_final = false;
                continue;
            }
            newlines += 1;
            if newlines == n {
                return Ok(start + i as u64 + 1);
            }
        }
        end = start;
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tail_is_found_from_the_end() {
        let dir = std::env::temp_dir().join(format!("moli-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tail.jsonl");
        // Long enough to cross several read blocks.
        let line = "x".repeat(1000);
        let text = (0..300).fold(String::new(), |mut t, i| {
            use std::fmt::Write as _;
            let _ = writeln!(t, "{i} {line}");
            t
        });
        std::fs::write(&path, &text).unwrap();
        let tail = last_lines(&path, 3).unwrap();
        assert_eq!(tail.lines().count(), 3);
        assert!(tail.starts_with("297 "));
        assert_eq!(
            last_lines(&path, 1000).unwrap(),
            text,
            "fewer lines: the whole file"
        );
        assert_eq!(last_lines(&path, 0).unwrap(), "");
        std::fs::write(&path, "a\nb\nc").unwrap(); // no final newline
        assert_eq!(last_lines(&path, 2).unwrap(), "b\nc");
        let _ = std::fs::remove_dir_all(dir);
    }
}
