//! The wire format: a 2-byte big-endian length, then the datagram.

use std::io;

use tokio::io::{
    AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, BufWriter,
};

/// The longest datagram a frame can carry, set by its 2-byte length.
pub const MAX_DATAGRAM: usize = u16::MAX as usize;

/// The read and write buffer on each side of the TCP stream, as in the Go tool.
const STREAM_BUFFER: usize = 256 << 10;

/// Reads frames from a TCP stream.
#[derive(Debug)]
pub(crate) struct FrameReader<R> {
    reader: BufReader<R>,
    datagram: Box<[u8]>,
}

impl<R: AsyncRead + Unpin> FrameReader<R> {
    pub(crate) fn new(stream: R) -> Self {
        Self {
            reader: BufReader::with_capacity(STREAM_BUFFER, stream),
            datagram: vec![0; MAX_DATAGRAM].into_boxed_slice(),
        }
    }

    /// Reads the next datagram, or returns `None` where the stream ends between two frames.
    ///
    /// # Errors
    /// Returns `UnexpectedEof` for a stream that ends inside a frame, or the stream's error.
    pub(crate) async fn read(&mut self) -> io::Result<Option<&[u8]>> {
        if self.reader.fill_buf().await?.is_empty() {
            return Ok(None);
        }
        let len = usize::from(self.reader.read_u16().await?);
        // `datagram` holds MAX_DATAGRAM bytes, the most a u16 length can ask for.
        let datagram = &mut self.datagram[..len];
        self.reader.read_exact(datagram).await?;
        Ok(Some(&*datagram))
    }
}

/// Writes frames to a TCP stream through a buffer, so a burst goes out in large writes.
#[derive(Debug)]
pub(crate) struct FrameWriter<W> {
    writer: BufWriter<W>,
}

impl<W: AsyncWrite + Unpin> FrameWriter<W> {
    pub(crate) fn new(stream: W) -> Self {
        Self {
            writer: BufWriter::with_capacity(STREAM_BUFFER, stream),
        }
    }

    /// Buffers one frame, writing out a full buffer on the way.
    ///
    /// # Errors
    /// Returns `InvalidInput` for a datagram longer than [`MAX_DATAGRAM`], or the stream's
    /// error.
    pub(crate) async fn write(&mut self, datagram: &[u8]) -> io::Result<()> {
        let len = u16::try_from(datagram.len()).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "datagram longer than a frame can carry",
            )
        })?;
        self.writer.write_all(&len.to_be_bytes()).await?;
        self.writer.write_all(datagram).await
    }

    /// Writes out everything buffered.
    ///
    /// # Errors
    /// Returns the stream's error.
    pub(crate) async fn flush(&mut self) -> io::Result<()> {
        self.writer.flush().await
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::duplex;

    use super::*;

    fn patterned(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    async fn encode(datagrams: &[Vec<u8>]) -> Vec<u8> {
        let mut wire = Vec::new();
        let mut writer = FrameWriter::new(&mut wire);
        for datagram in datagrams {
            writer.write(datagram).await.expect("write a frame");
        }
        writer.flush().await.expect("flush the frames");
        wire
    }

    async fn decode(wire: &[u8]) -> io::Result<Vec<Vec<u8>>> {
        let mut reader = FrameReader::new(wire);
        let mut datagrams = Vec::new();
        while let Some(datagram) = reader.read().await? {
            datagrams.push(datagram.to_vec());
        }
        Ok(datagrams)
    }

    #[tokio::test]
    async fn test_frame_header_is_big_endian_length() {
        let wire = encode(&[vec![0xAB; 3], vec![0xCD; 0x0102]]).await;
        assert_eq!(wire[..5], [0x00, 0x03, 0xAB, 0xAB, 0xAB]);
        assert_eq!(wire[5..7], [0x01, 0x02]);
        assert_eq!(wire.len(), 5 + 2 + 0x0102);
    }

    #[tokio::test]
    async fn test_frames_of_boundary_sizes_round_trip() {
        let datagrams: Vec<_> = [0, 1, 1420, 60032, MAX_DATAGRAM].map(patterned).into();
        let wire = encode(&datagrams).await;
        assert_eq!(decode(&wire).await.expect("decode the frames"), datagrams);
    }

    #[tokio::test]
    async fn test_frames_through_a_narrow_pipe_round_trip() {
        let datagrams: Vec<_> = [7, 0, 60032, 3].map(patterned).into();
        let (near, far) = duplex(7);
        let sent = datagrams.clone();
        let writer = tokio::spawn(async move {
            let mut writer = FrameWriter::new(near);
            for datagram in &sent {
                writer.write(datagram).await.expect("write a frame");
            }
            writer.flush().await.expect("flush the frames");
        });
        let mut reader = FrameReader::new(far);
        for expected in &datagrams {
            let datagram = reader.read().await.expect("read a frame").expect("a frame");
            assert_eq!(datagram, expected.as_slice());
        }
        writer.await.expect("writer task");
        assert_eq!(reader.read().await.expect("read the end"), None);
    }

    #[tokio::test]
    async fn test_frame_writer_datagram_too_long_is_invalid_input() {
        let mut wire = Vec::new();
        let mut writer = FrameWriter::new(&mut wire);
        let error = writer
            .write(&patterned(MAX_DATAGRAM + 1))
            .await
            .expect_err("too long");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[tokio::test]
    async fn test_frame_reader_empty_stream_has_no_frames() {
        assert_eq!(
            decode(&[]).await.expect("decode nothing"),
            Vec::<Vec<u8>>::new()
        );
    }

    #[tokio::test]
    async fn test_frame_reader_end_inside_header_is_unexpected_eof() {
        let error = decode(&[0x00]).await.expect_err("cut header");
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[tokio::test]
    async fn test_frame_reader_end_inside_datagram_is_unexpected_eof() {
        let error = decode(&[0x00, 0x04, 1, 2]).await.expect_err("cut datagram");
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    }
}
