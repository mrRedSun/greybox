//! Reading a real file the way a sandbox may see it.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

use greybox_core::{Content, Lexicon, classify};

/// What a real file holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inspection {
    /// Text to translate, as stored.
    Text(String),
    /// Binary or large, without a real term in it.
    Plain,
    /// Binary or large, with a real term in it.
    Telling,
}

/// Longer than any term, so that none is missed between two chunks.
const OVERLAP: usize = 1024;
const CHUNK: usize = 1 << 20;

fn tells(file: &mut File, lexicon: &Lexicon) -> io::Result<bool> {
    file.seek(SeekFrom::Start(0))?;
    let mut window: Vec<u8> = Vec::new();
    loop {
        let start = window.len().saturating_sub(OVERLAP);
        window.drain(..start);
        let limit = u64::try_from(CHUNK).map_err(io::Error::other)?;
        let read = Read::by_ref(file).take(limit).read_to_end(&mut window)?;
        if lexicon.find_real(&window).is_some() {
            return Ok(true);
        }
        if read == 0 {
            return Ok(false);
        }
    }
}

/// Classifies an open file and searches it for real terms.
///
/// # Errors
/// When the file cannot be read.
pub fn inspect(file: &mut File, lexicon: &Lexicon, max_text: u64) -> io::Result<Inspection> {
    if file.metadata()?.len() <= max_text {
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(0))?;
        file.read_to_end(&mut bytes)?;
        match classify(&bytes, max_text) {
            Content::Text(text) => return Ok(Inspection::Text(text.to_owned())),
            Content::Opaque => {}
        }
    }
    Ok(if tells(file, lexicon)? {
        Inspection::Telling
    } else {
        Inspection::Plain
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use greybox_core::{Lexicon, TermSpec};

    use super::{CHUNK, Inspection, inspect};

    #[test]
    fn a_term_across_two_chunks_is_found() {
        let spec = TermSpec {
            real: "Dyson".into(),
            alias: "Myson".into(),
            exact: false,
        };
        let lexicon = Lexicon::compile(&[spec]).unwrap();
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&vec![0; CHUNK - 2]).unwrap();
        assert_eq!(inspect(&mut file, &lexicon, 10).unwrap(), Inspection::Plain);
        file.write_all(b"Dyson").unwrap();
        assert_eq!(
            inspect(&mut file, &lexicon, 10).unwrap(),
            Inspection::Telling
        );
    }
}
