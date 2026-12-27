//! One Parquet segment file: written under a temporary name, renamed when complete.

use std::fs::File;
use std::io::{BufWriter, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow_array::{ArrayRef, BinaryArray, RecordBatch, UInt64Array};
use arrow_schema::{DataType, Field, Schema};
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;
use sha2::{Digest as _, Sha256};

use crate::Row;

/// Rows per row group: bounds the memory a segment needs while it is written.
const ROW_GROUP_ROWS: usize = 50_000;

/// Why a segment could not be written.
#[derive(Debug)]
pub enum WriteError {
    /// The file system refused.
    Io(std::io::Error),
    /// The Parquet encoder refused.
    Parquet(String),
}

/// The columns of every segment.
#[must_use]
pub(crate) fn schema() -> Arc<Schema> {
    Arc::new(Schema::new(vec![
        Field::new("state_version", DataType::UInt64, false),
        Field::new("raw_ledger_transaction", DataType::Binary, false),
        Field::new("ledger_receipt_sbor", DataType::Binary, false),
        Field::new("identifiers_sbor", DataType::Binary, false),
    ]))
}

/// A segment being written.
pub struct SegmentWriter {
    writer: ArrowWriter<BufWriter<File>>,
    tmp: PathBuf,
    target: PathBuf,
    rows: u64,
}

impl std::fmt::Debug for SegmentWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SegmentWriter")
            .field("target", &self.target)
            .field("rows", &self.rows)
            .finish_non_exhaustive()
    }
}

impl SegmentWriter {
    /// Starts `dir/name` (as `dir/.name.tmp` until finished).
    ///
    /// # Errors
    /// [`WriteError`] when the file cannot be created.
    pub fn create(dir: &Path, name: &str) -> Result<Self, WriteError> {
        let tmp = dir.join(format!(".{name}.tmp"));
        let file = File::create(&tmp).map_err(WriteError::Io)?;
        let props = WriterProperties::builder()
            .set_compression(Compression::ZSTD(
                ZstdLevel::try_new(3).map_err(|e| WriteError::Parquet(e.to_string()))?,
            ))
            .set_dictionary_enabled(false)
            .set_max_row_group_row_count(Some(ROW_GROUP_ROWS))
            .build();
        let writer = ArrowWriter::try_new(BufWriter::new(file), schema(), Some(props))
            .map_err(|e| WriteError::Parquet(e.to_string()))?;
        Ok(Self {
            writer,
            tmp,
            target: dir.join(name),
            rows: 0,
        })
    }

    /// Appends rows.
    ///
    /// # Errors
    /// [`WriteError`] when the encoder or the disk refuses.
    pub fn append(&mut self, rows: &[Row]) -> Result<(), WriteError> {
        let columns: Vec<ArrayRef> = vec![
            Arc::new(UInt64Array::from_iter_values(
                rows.iter().map(|r| r.state_version),
            )),
            Arc::new(BinaryArray::from_iter_values(
                rows.iter().map(|r| r.raw_ledger_transaction.as_slice()),
            )),
            Arc::new(BinaryArray::from_iter_values(
                rows.iter().map(|r| r.ledger_receipt_sbor.as_slice()),
            )),
            Arc::new(BinaryArray::from_iter_values(
                rows.iter().map(|r| r.identifiers_sbor.as_slice()),
            )),
        ];
        let batch = RecordBatch::try_new(schema(), columns)
            .map_err(|e| WriteError::Parquet(e.to_string()))?;
        self.writer
            .write(&batch)
            .map_err(|e| WriteError::Parquet(e.to_string()))?;
        self.rows = self.rows.saturating_add(rows.len() as u64);
        Ok(())
    }

    /// Closes the file, syncs it, renames it into place and returns rows, bytes and SHA-256.
    ///
    /// # Errors
    /// [`WriteError`] when closing, syncing, hashing or renaming fails.
    pub fn finish(self) -> Result<(u64, u64, String), WriteError> {
        let file = self
            .writer
            .into_inner()
            .map_err(|e| WriteError::Parquet(e.to_string()))?;
        let file = file
            .into_inner()
            .map_err(|e| WriteError::Io(e.into_error()))?;
        file.sync_all().map_err(WriteError::Io)?;
        let (bytes, sha256) = hash_file(&self.tmp).map_err(WriteError::Io)?;
        std::fs::rename(&self.tmp, &self.target).map_err(WriteError::Io)?;
        Ok((self.rows, bytes, sha256))
    }
}

/// Size and SHA-256 (hex) of a file, read in chunks.
///
/// # Errors
/// When the file cannot be read.
pub(crate) fn hash_file(path: &Path) -> std::io::Result<(u64, String)> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    Ok((total, hex::encode(hasher.finalize())))
}
