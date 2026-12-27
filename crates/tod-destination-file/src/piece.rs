/// `cut_partial_line` scans backward from the end of the file, reading at most `PIECE` bytes per read.
pub(crate) const PIECE: usize = 4096;
