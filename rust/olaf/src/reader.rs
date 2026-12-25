// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
// Olaf: Copyright (C) 2019-2025  Joren Six
// Rust port: Copyright (C) 2026  the olaf-rs contributors
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

//! Raw mono 32-bit float PCM reader (`olaf_reader_stream.c`).

use std::fs::File;
use std::io::{self, BufReader, Read};

/// Samples from a caller-owned decoder (see [`Reader::from_pcm`]).
pub type PcmRead = Box<dyn FnMut(&mut [f32]) -> i32>;

/// Reads little-endian `f32` samples from a file or standard input, one hop
/// at a time.
pub struct Reader {
    source: Box<dyn Read>,
    pcm: Option<PcmRead>,
    hop: usize,
    bytes: Vec<u8>,
    total_samples_read: usize,
    failed: bool,
    end_of_file_reached: bool,
}

impl Reader {
    /// Opens `source`, or standard input for `None`. On failure prints the C
    /// message and returns the OS error.
    ///
    /// # Errors
    ///
    /// When `source` can't be opened.
    pub fn new(hop: usize, source: Option<&str>) -> io::Result<Reader> {
        let input: Box<dyn Read> = match source {
            None => Box::new(BufReader::with_capacity(1 << 16, io::stdin())),
            Some(path) => match File::open(path) {
                Ok(f) => Box::new(BufReader::with_capacity(1 << 16, f)),
                Err(e) => {
                    crate::ceprintln!("Audio file {path} not found or unreadable.");
                    return Err(e);
                }
            },
        };
        Ok(Reader {
            source: input,
            pcm: None,
            hop,
            bytes: vec![0; hop * 4],
            total_samples_read: 0,
            failed: false,
            end_of_file_reached: false,
        })
    }

    /// A reader that takes samples from `read` instead of a file
    /// (`config->pcmRead`): it fills the slice it is given and returns how
    /// many samples it wrote, 0 at the end and a negative value on failure.
    #[must_use]
    pub fn from_pcm(hop: usize, read: PcmRead) -> Reader {
        Reader {
            source: Box::new(io::empty()),
            pcm: Some(read),
            hop,
            bytes: Vec::new(),
            total_samples_read: 0,
            failed: false,
            end_of_file_reached: false,
        }
    }

    /// Reads up to one hop of fresh samples into `samples` and returns how many
    /// complete samples were read, like `fread` with a 4-byte item size.
    pub fn read_samples(&mut self, samples: &mut [f32]) -> usize {
        if let Some(read) = self.pcm.as_mut() {
            let n = usize::try_from(read(&mut samples[..self.hop]))
                .ok()
                .filter(|&n| n <= self.hop);
            self.failed = n.is_none();
            self.end_of_file_reached = n.is_none_or(|n| n < self.hop);
            let n = n.unwrap_or(0);
            self.total_samples_read += n;
            return n;
        }
        let want = self.hop * 4;
        let mut got = 0;
        while got < want {
            match self.source.read(&mut self.bytes[got..want]) {
                Ok(0) => {
                    self.end_of_file_reached = true;
                    break;
                }
                Ok(n) => got += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => {
                    crate::ceprintln!("Error while reading audio file");
                    self.end_of_file_reached = true;
                    self.failed = true;
                    break;
                }
            }
        }
        let n = got / 4;
        for (i, chunk) in self.bytes[..n * 4].chunks_exact(4).enumerate() {
            samples[i] = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        self.total_samples_read += n;
        n
    }

    /// Whether a read failed.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// Samples read so far.
    #[must_use]
    pub fn total_samples_read(&self) -> usize {
        self.total_samples_read
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if !self.end_of_file_reached {
            crate::ceprintln!("Warning: not reached end of file");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::float_cmp, reason = "exact expected values")]
    fn samples_from_a_callback() {
        let mut chunks = vec![-1, 9, 0, 2, 4].into_iter();
        let mut reader = Reader::from_pcm(
            4,
            Box::new(move |out: &mut [f32]| {
                assert_eq!(out.len(), 4);
                let n = chunks.next_back().unwrap();
                for (i, s) in out
                    .iter_mut()
                    .take(usize::try_from(n).unwrap_or(0))
                    .enumerate()
                {
                    *s = f32::from(u8::try_from(i).unwrap());
                }
                n
            }),
        );
        let mut samples = [7.0f32; 6];
        assert_eq!(reader.read_samples(&mut samples), 4);
        assert_eq!(samples, [0.0, 1.0, 2.0, 3.0, 7.0, 7.0]);
        assert!(!reader.failed && !reader.end_of_file_reached);
        assert_eq!(reader.read_samples(&mut samples), 2);
        assert!(!reader.failed && reader.end_of_file_reached);
        assert_eq!(reader.read_samples(&mut samples), 0);
        assert!(!reader.failed && reader.end_of_file_reached);
        assert_eq!(reader.total_samples_read(), 6);
        // More than asked for, or a negative count, is a failure.
        assert_eq!(reader.read_samples(&mut samples), 0);
        assert!(reader.failed && reader.end_of_file_reached);
        assert_eq!(reader.read_samples(&mut samples), 0);
        assert!(reader.failed);
        assert_eq!(reader.total_samples_read(), 6);
    }

    struct Script {
        steps: Vec<io::Result<Vec<u8>>>,
    }

    impl Read for Script {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.steps.is_empty() {
                return Ok(0);
            }
            self.steps.remove(0).map(|bytes| {
                buf[..bytes.len()].copy_from_slice(&bytes);
                bytes.len()
            })
        }
    }

    fn scripted(hop: usize, steps: Vec<io::Result<Vec<u8>>>) -> Reader {
        let mut reader = Reader::from_pcm(hop, Box::new(|_| 0));
        reader.pcm = None;
        reader.bytes = vec![0; hop * 4];
        reader.source = Box::new(Script { steps });
        reader
    }

    fn le_bytes(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn missing_file_is_an_error() {
        let path = std::env::temp_dir().join("olaf-reader-test-does-not-exist.raw");
        let error = Reader::new(4, path.to_str()).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    #[allow(clippy::float_cmp, reason = "exact expected values")]
    fn file_is_read_one_hop_at_a_time() {
        let path =
            std::env::temp_dir().join(format!("olaf-reader-test-{}.raw", std::process::id()));
        let mut bytes = le_bytes(&[0.5, -1.0, 2.0, 3.0, 4.0, 5.0]);
        bytes.extend_from_slice(&[1, 2, 3]);
        std::fs::write(&path, bytes).unwrap();
        let mut reader = Reader::new(4, path.to_str()).unwrap();
        std::fs::remove_file(&path).unwrap();
        let mut samples = [0.0f32; 4];
        assert_eq!(reader.read_samples(&mut samples), 4);
        assert_eq!(samples, [0.5, -1.0, 2.0, 3.0]);
        assert!(!reader.end_of_file_reached);
        assert_eq!(reader.read_samples(&mut samples), 2);
        assert_eq!(samples[..2], [4.0, 5.0]);
        assert!(reader.end_of_file_reached && !reader.failed());
        assert_eq!(reader.total_samples_read(), 6);
    }

    #[test]
    #[allow(clippy::float_cmp, reason = "exact expected values")]
    fn short_and_interrupted_reads_fill_the_hop() {
        let mut reader = scripted(
            2,
            vec![
                Ok(le_bytes(&[1.0])[..3].to_vec()),
                Err(io::ErrorKind::Interrupted.into()),
                Ok(le_bytes(&[1.0])[3..].to_vec()),
                Ok(le_bytes(&[2.0])),
            ],
        );
        let mut samples = [0.0f32; 2];
        assert_eq!(reader.read_samples(&mut samples), 2);
        assert_eq!(samples, [1.0, 2.0]);
        assert!(!reader.end_of_file_reached && !reader.failed());
        assert_eq!(reader.read_samples(&mut samples), 0);
        assert!(reader.end_of_file_reached && !reader.failed());
    }

    #[test]
    #[allow(clippy::float_cmp, reason = "exact expected values")]
    fn read_error_keeps_the_samples_read_so_far() {
        let mut reader = scripted(
            2,
            vec![Ok(le_bytes(&[7.0])), Err(io::ErrorKind::BrokenPipe.into())],
        );
        let mut samples = [0.0f32; 2];
        assert_eq!(reader.read_samples(&mut samples), 1);
        assert_eq!(samples[0], 7.0);
        assert!(reader.failed() && reader.end_of_file_reached);
        assert_eq!(reader.total_samples_read(), 1);
    }
}
