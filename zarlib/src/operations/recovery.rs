use super::{COMPRESSED_STREAM_BLOCK_SIZE, EncodingOptions, StreamBlockId};
use crate::BlockFrame;
use std::io::{self, Cursor, Read, Write};
use std::time::Duration;

const MAX_RECOVERY_FRAME: usize = 2 * COMPRESSED_STREAM_BLOCK_SIZE + 32;
const RECOVERY_MAGIC: &[u8; 8] = b"ZARREC01";

/// Limits reconnection attempts during a single recoverable transfer.
#[derive(Debug, Clone, Copy)]
pub struct StreamRecoveryOptions {
    /// Maximum total reconnect attempts after the initial connection.
    pub max_reconnects: usize,
    /// Delay before each reconnect attempt.
    pub reconnect_delay: Duration,
}

impl Default for StreamRecoveryOptions {
    fn default() -> Self {
        Self {
            max_reconnects: 3,
            reconnect_delay: Duration::from_millis(100),
        }
    }
}

fn retryable(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::UnexpectedEof
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionRefused
            | io::ErrorKind::NotConnected
            | io::ErrorKind::TimedOut
            | io::ErrorKind::WouldBlock
    )
}

fn retry(error: io::Error, options: StreamRecoveryOptions, attempts: &mut usize) -> io::Result<()> {
    if !retryable(&error) || *attempts >= options.max_reconnects {
        return Err(error);
    }
    *attempts += 1;
    std::thread::sleep(options.reconnect_delay);
    Ok(())
}

fn recovery_block_index(index: u64) -> io::Result<u32> {
    u32::try_from(index).map_err(|_| io::Error::other("transport block index exhausted"))
}

fn connection<S: Read + Write>(
    current: &mut Option<S>,
    connect: &mut impl FnMut() -> io::Result<S>,
    options: StreamRecoveryOptions,
    attempts: &mut usize,
    sending: bool,
) -> io::Result<()> {
    while current.is_none() {
        let result = connect().and_then(|mut stream| {
            if sending {
                stream.write_all(RECOVERY_MAGIC)?;
                stream.flush()?;
            } else {
                let mut magic = [0; 8];
                stream.read_exact(&mut magic)?;
                if &magic != RECOVERY_MAGIC {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid recovery protocol",
                    ));
                }
            }
            Ok(stream)
        });
        match result {
            Ok(stream) => *current = Some(stream),
            Err(error) => retry(error, options, attempts)?,
        }
    }
    Ok(())
}

/// Sends a byte stream with compressed blocks and automatic retransmission.
///
/// Both endpoints must use this recovery protocol; it is not compatible with
/// `CompressedStream`. The connector must establish and authenticate the same
/// peer on every call and configure appropriate I/O timeouts. One encoded block
/// is retained until acknowledged. The source must not change during transfer.
/// Source errors, invalid acknowledgements, and non-transient connection errors
/// are returned without retry. A failure can leave partial output at the peer.
pub fn send_recoverable_stream<R: Read, S: Read + Write>(
    source: &mut R,
    options: StreamRecoveryOptions,
    mut connect: impl FnMut() -> io::Result<S>,
) -> io::Result<()> {
    let mut stream_id = [0; 16];
    getrandom::fill(&mut stream_id).map_err(|error| io::Error::other(error.to_string()))?;
    let mut current = None;
    let mut attempts = 0;
    let mut index = 0_u64;
    let mut buffer = vec![0; COMPRESSED_STREAM_BLOCK_SIZE];
    loop {
        let mut count = 0;
        while count < buffer.len() {
            match source.read(&mut buffer[count..]) {
                Ok(0) => break,
                Ok(read) => count += read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        let (packet, expected) = if count == 0 {
            let mut packet = vec![0; 4];
            packet.extend_from_slice(&stream_id);
            packet.extend_from_slice(&index.to_le_bytes());
            let mut expected = vec![2];
            expected.extend_from_slice(&stream_id);
            expected.extend_from_slice(&index.to_le_bytes());
            (packet, expected)
        } else {
            let block_index = recovery_block_index(index)?;
            let encoded = encode_block(
                StreamBlockId {
                    stream_id,
                    block_index,
                },
                &buffer[..count],
            )?;
            let mut packet = Vec::with_capacity(4 + encoded.len());
            packet.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
            packet.extend_from_slice(&encoded);
            let mut expected = vec![1];
            expected.extend_from_slice(&stream_id);
            expected.extend_from_slice(&block_index.to_le_bytes());
            (packet, expected)
        };
        loop {
            connection(&mut current, &mut connect, options, &mut attempts, true)?;
            let stream = current.as_mut().expect("connection is established");
            let result = (|| {
                stream.write_all(&packet)?;
                stream.flush()?;
                let mut acknowledgement = vec![0; expected.len()];
                stream.read_exact(&mut acknowledgement)?;
                if acknowledgement != expected {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid recovery acknowledgement",
                    ));
                }
                Ok(())
            })();
            match result {
                Ok(()) => break,
                Err(error) => {
                    current = None;
                    retry(error, options, &mut attempts)?;
                }
            }
        }
        if count == 0 {
            return Ok(());
        }
        index += 1;
    }
}

enum Packet {
    Block(Vec<u8>),
    End([u8; 16], u64),
}

fn read_packet(stream: &mut impl Read) -> io::Result<Packet> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length == 0 {
        let mut id = [0; 16];
        let mut count = [0; 8];
        stream.read_exact(&mut id)?;
        stream.read_exact(&mut count)?;
        return Ok(Packet::End(id, u64::from_le_bytes(count)));
    }
    if length > MAX_RECOVERY_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "recovery frame too large",
        ));
    }
    let mut encoded = vec![0; length];
    stream.read_exact(&mut encoded)?;
    Ok(Packet::Block(encoded))
}

/// Receives a recoverable byte stream and writes each block exactly once.
///
/// The connector must accept or establish the same authenticated peer on every
/// call. State is retained only while this function is running; process restarts
/// and transferring a session between receivers are not supported. Data is
/// acknowledged after `write_all`, not after durable storage. On error the
/// destination may contain partial output; stage it for atomic publication.
/// Completion is uncertain if the final acknowledgement is lost after it was
/// sent, so a sender error does not prove that the receiver failed.
pub fn receive_recoverable_stream<W: Write, S: Read + Write>(
    destination: &mut W,
    options: StreamRecoveryOptions,
    mut connect: impl FnMut() -> io::Result<S>,
) -> io::Result<()> {
    let mut current = None;
    let mut attempts = 0;
    let mut stream_id = None;
    let mut index = 0_u64;
    let mut previous: Option<Vec<u8>> = None;
    loop {
        connection(&mut current, &mut connect, options, &mut attempts, false)?;
        let stream = current.as_mut().expect("connection is established");
        let packet = match read_packet(stream) {
            Ok(packet) => packet,
            Err(error) => {
                current = None;
                retry(error, options, &mut attempts)?;
                continue;
            }
        };
        let (acknowledgement, finished) = match packet {
            Packet::Block(encoded) => {
                let (id, bytes) = decode_block(&encoded)?;
                if stream_id.is_some_and(|expected| expected != id.stream_id) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "recovery stream ID changed",
                    ));
                }
                if u64::from(id.block_index) == index {
                    destination.write_all(&bytes)?;
                    stream_id = Some(id.stream_id);
                    index += 1;
                    previous = Some(encoded);
                } else if index.checked_sub(1) != Some(u64::from(id.block_index))
                    || previous.as_ref() != Some(&encoded)
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "unexpected recovery block",
                    ));
                }
                let mut ack = vec![1];
                ack.extend_from_slice(&id.stream_id);
                ack.extend_from_slice(&id.block_index.to_le_bytes());
                (ack, false)
            }
            Packet::End(id, count) => {
                if stream_id.is_some_and(|expected| expected != id) || count != index {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid recovery completion",
                    ));
                }
                stream_id = Some(id);
                let mut ack = vec![2];
                ack.extend_from_slice(&id);
                ack.extend_from_slice(&count.to_le_bytes());
                (ack, true)
            }
        };
        let result = stream
            .write_all(&acknowledgement)
            .and_then(|()| stream.flush());
        match result {
            Ok(()) if finished => return Ok(()),
            Ok(()) => {}
            Err(error) => {
                current = None;
                retry(error, options, &mut attempts)?;
            }
        }
    }
}

fn encode_block(id: StreamBlockId, bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut contents = Vec::with_capacity(16 + bytes.len());
    contents.extend_from_slice(&id.stream_id);
    contents.extend_from_slice(bytes);
    let frame = BlockFrame::from_uncompressed_compressed(
        id.block_index,
        &contents,
        EncodingOptions::default().compression_level,
    )
    .map_err(io::Error::other)?;
    let mut encoded = Vec::new();
    frame.write_to(&mut encoded).map_err(io::Error::other)?;
    Ok(encoded)
}

fn decode_block(encoded: &[u8]) -> io::Result<(StreamBlockId, Vec<u8>)> {
    if encoded.len() > MAX_RECOVERY_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "recovery frame too large",
        ));
    }
    let mut reader = Cursor::new(encoded);
    let frame = BlockFrame::read_from(&mut reader, MAX_RECOVERY_FRAME)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if frame.flags != 0 || reader.position() != encoded.len() as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid recovery frame",
        ));
    }
    let contents = frame
        .uncompressed_at_most(COMPRESSED_STREAM_BLOCK_SIZE + 16)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if contents.len() <= 16 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "empty recovery block",
        ));
    }
    let mut stream_id = [0; 16];
    stream_id.copy_from_slice(&contents[..16]);
    Ok((
        StreamBlockId {
            stream_id,
            block_index: frame.block_index,
        },
        contents[16..].to_vec(),
    ))
}

#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
mod tests {
    use super::*;

    trait ReadWrite: Read + Write {}

    impl<T: Read + Write> ReadWrite for T {}

    struct ScriptedStream {
        input: Cursor<Vec<u8>>,
    }

    struct AcknowledgingStream {
        acknowledgements: Cursor<Vec<u8>>,
    }

    struct InterruptedOnce {
        input: Cursor<Vec<u8>>,
        interrupted: bool,
    }

    struct ResetAckStream;

    struct FailingAckStream {
        input: Cursor<Vec<u8>>,
    }

    impl Read for InterruptedOnce {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if !self.interrupted {
                self.interrupted = true;
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
            self.input.read(buffer)
        }
    }

    impl Read for ResetAckStream {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::ConnectionReset))
        }
    }

    impl Write for ResetAckStream {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            Ok(buffer.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for FailingAckStream {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.input.read(buffer)
        }
    }

    impl Write for FailingAckStream {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::ConnectionReset))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for AcknowledgingStream {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.acknowledgements.read(buffer)
        }
    }

    impl Write for AcknowledgingStream {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            if buffer == RECOVERY_MAGIC {
                return Ok(buffer.len());
            }
            let length = u32::from_le_bytes(buffer[..4].try_into().unwrap()) as usize;
            let acknowledgement = if length == 0 {
                let mut ack = vec![2];
                ack.extend_from_slice(&buffer[4..]);
                ack
            } else {
                let (id, _) = decode_block(&buffer[4..])?;
                let mut ack = vec![1];
                ack.extend_from_slice(&id.stream_id);
                ack.extend_from_slice(&id.block_index.to_le_bytes());
                ack
            };
            self.acknowledgements = Cursor::new(acknowledgement);
            Ok(buffer.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for ScriptedStream {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.input.read(buffer)
        }
    }

    impl Write for ScriptedStream {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            Ok(buffer.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct FailingDestination;

    impl Write for FailingDestination {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "destination failed",
            ))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct FailingSource;

    impl Read for FailingSource {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "source failed"))
        }
    }

    fn wire_block(id: StreamBlockId, data: &[u8]) -> Vec<u8> {
        let encoded = encode_block(id, data).unwrap();
        let mut wire = (encoded.len() as u32).to_le_bytes().to_vec();
        wire.extend(encoded);
        wire
    }

    fn wire_end(stream_id: [u8; 16], count: u64) -> Vec<u8> {
        let mut wire = 0_u32.to_le_bytes().to_vec();
        wire.extend_from_slice(&stream_id);
        wire.extend_from_slice(&count.to_le_bytes());
        wire
    }

    fn receive_wire(wire: Vec<u8>) -> io::Result<Vec<u8>> {
        let mut input = RECOVERY_MAGIC.to_vec();
        input.extend(wire);
        let mut stream = Some(ScriptedStream {
            input: Cursor::new(input),
        });
        let mut output = Vec::new();
        receive_recoverable_stream(&mut output, StreamRecoveryOptions::default(), || {
            Ok(stream.take().unwrap())
        })?;
        Ok(output)
    }

    #[test]
    fn recovery_retry_policy_classifies_transient_errors_and_enforces_limit() {
        for kind in [
            io::ErrorKind::UnexpectedEof,
            io::ErrorKind::BrokenPipe,
            io::ErrorKind::ConnectionAborted,
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::ConnectionRefused,
            io::ErrorKind::NotConnected,
            io::ErrorKind::TimedOut,
            io::ErrorKind::WouldBlock,
        ] {
            assert!(retryable(&io::Error::from(kind)), "{kind:?}");
        }
        assert!(!retryable(&io::Error::other("permanent failure")));
        let options = StreamRecoveryOptions {
            max_reconnects: 1,
            reconnect_delay: Duration::ZERO,
        };
        let mut attempts = 0;
        retry(
            io::Error::from(io::ErrorKind::ConnectionReset),
            options,
            &mut attempts,
        )
        .unwrap();
        assert_eq!(attempts, 1);
        assert_eq!(
            retry(
                io::Error::from(io::ErrorKind::ConnectionReset),
                options,
                &mut attempts,
            )
            .unwrap_err()
            .kind(),
            io::ErrorKind::ConnectionReset
        );
        assert_eq!(
            retry(
                io::Error::other("permanent"),
                StreamRecoveryOptions::default(),
                &mut attempts,
            )
            .unwrap_err()
            .kind(),
            io::ErrorKind::Other
        );
    }

    #[test]
    fn recovery_connection_retries_and_checks_receiver_handshake() {
        let options = StreamRecoveryOptions {
            max_reconnects: 1,
            reconnect_delay: Duration::ZERO,
        };
        let mut attempts = 0;
        let mut current = None;
        let mut retries = 0;
        connection(
            &mut current,
            &mut || {
                attempts += 1;
                if attempts == 1 {
                    Err(io::Error::from(io::ErrorKind::ConnectionRefused))
                } else {
                    let mut input = RECOVERY_MAGIC.to_vec();
                    input.extend(wire_end([9; 16], 0));
                    Ok(ScriptedStream {
                        input: Cursor::new(input),
                    })
                }
            },
            options,
            &mut retries,
            false,
        )
        .unwrap();
        assert_eq!(attempts, 2);
        assert!(current.is_some());

        let mut invalid_current = None;
        let mut invalid_attempts = 0;
        let mut connections = 0;
        let error = connection(
            &mut invalid_current,
            &mut || {
                connections += 1;
                Ok(ScriptedStream {
                    input: Cursor::new(b"not-magic".to_vec()),
                })
            },
            StreamRecoveryOptions::default(),
            &mut invalid_attempts,
            false,
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(connections, 1);
    }

    #[test]
    fn recovery_sender_transmits_data_and_empty_end_packet() {
        let options = StreamRecoveryOptions {
            reconnect_delay: Duration::ZERO,
            ..StreamRecoveryOptions::default()
        };
        send_recoverable_stream(
            &mut InterruptedOnce {
                input: Cursor::new(b"payload".to_vec()),
                interrupted: false,
            },
            options,
            || {
                Ok(AcknowledgingStream {
                    acknowledgements: Cursor::new(Vec::new()),
                })
            },
        )
        .unwrap();
        send_recoverable_stream(&mut Cursor::new(b""), options, || {
            Ok(AcknowledgingStream {
                acknowledgements: Cursor::new(Vec::new()),
            })
        })
        .unwrap();

        let mut connections = 0;
        send_recoverable_stream(&mut Cursor::new(b"retry"), options, || {
            connections += 1;
            if connections == 1 {
                Ok(Box::new(ResetAckStream) as Box<dyn ReadWrite>)
            } else {
                Ok(Box::new(AcknowledgingStream {
                    acknowledgements: Cursor::new(Vec::new()),
                }) as Box<dyn ReadWrite>)
            }
        })
        .unwrap();
        assert_eq!(connections, 2);
    }

    #[test]
    fn recovery_receiver_acknowledges_duplicate_blocks_without_writing_twice() {
        let id = StreamBlockId {
            stream_id: [8; 16],
            block_index: 0,
        };
        let block = wire_block(id, b"once");
        let mut wire = block.clone();
        wire.extend(block);
        wire.extend(wire_end(id.stream_id, 1));
        assert_eq!(receive_wire(wire).unwrap(), b"once");
    }

    #[test]
    fn recovery_receiver_reconnects_after_truncated_packet_and_lost_ack() {
        let id = StreamBlockId {
            stream_id: [6; 16],
            block_index: 0,
        };
        let block = wire_block(id, b"exactly once");
        let options = StreamRecoveryOptions {
            reconnect_delay: Duration::ZERO,
            ..StreamRecoveryOptions::default()
        };
        let mut connections = 0;
        let mut output = Vec::new();
        receive_recoverable_stream(&mut output, options, || {
            connections += 1;
            let mut input = RECOVERY_MAGIC.to_vec();
            if connections > 1 {
                input.extend(block.clone());
                input.extend(block.clone());
                input.extend(wire_end(id.stream_id, 1));
                Ok(Box::new(ScriptedStream {
                    input: Cursor::new(input),
                }) as Box<dyn ReadWrite>)
            } else {
                input.extend(block.clone());
                Ok(Box::new(FailingAckStream {
                    input: Cursor::new(input),
                }) as Box<dyn ReadWrite>)
            }
        })
        .unwrap();
        assert_eq!(connections, 2);
        assert_eq!(output, b"exactly once");
        FailingAckStream {
            input: Cursor::new(Vec::new()),
        }
        .flush()
        .unwrap();

        let mut connections = 0;
        let mut output = Vec::new();
        receive_recoverable_stream(&mut output, options, || {
            connections += 1;
            let mut input = RECOVERY_MAGIC.to_vec();
            if connections > 1 {
                input.extend(wire_end([7; 16], 0));
            }
            Ok(ScriptedStream {
                input: Cursor::new(input),
            })
        })
        .unwrap();
        assert_eq!(connections, 2);
        assert!(output.is_empty());
    }

    #[test]
    fn recovery_rejects_invalid_packets_stream_ids_and_completion() {
        let oversized = (u32::try_from(MAX_RECOVERY_FRAME + 1).unwrap().to_le_bytes()).to_vec();
        assert_eq!(
            receive_wire(oversized).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        let id = StreamBlockId {
            stream_id: [1; 16],
            block_index: 0,
        };
        let changed_id = StreamBlockId {
            stream_id: [2; 16],
            block_index: 1,
        };
        let mut changed = wire_block(id, b"first");
        changed.extend(wire_block(changed_id, b"second"));
        assert_eq!(
            receive_wire(changed).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        let mut unexpected = wire_block(
            StreamBlockId {
                stream_id: id.stream_id,
                block_index: 2,
            },
            b"out of order",
        );
        unexpected.extend(wire_end(id.stream_id, 1));
        assert_eq!(
            receive_wire(unexpected).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        assert_eq!(
            receive_wire(wire_end([3; 16], 1)).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn recovery_rejects_truncated_and_trailing_block_frames() {
        assert_eq!(
            decode_block(&[1, 2, 3]).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let id = StreamBlockId {
            stream_id: [4; 16],
            block_index: 0,
        };
        let mut encoded = encode_block(id, b"payload").unwrap();
        encoded.push(0);
        assert_eq!(
            decode_block(&encoded).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(
            decode_block(&vec![0; MAX_RECOVERY_FRAME + 1])
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        let empty = encode_block(
            StreamBlockId {
                stream_id: [4; 16],
                block_index: 0,
            },
            b"",
        )
        .unwrap();
        assert_eq!(
            decode_block(&empty).unwrap_err().to_string(),
            "empty recovery block"
        );
        let oversized = encode_block(
            StreamBlockId {
                stream_id: [4; 16],
                block_index: 0,
            },
            &vec![0; COMPRESSED_STREAM_BLOCK_SIZE + 1],
        )
        .unwrap();
        assert_eq!(
            decode_block(&oversized).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(
            recovery_block_index(u64::from(u32::MAX) + 1)
                .unwrap_err()
                .to_string(),
            "transport block index exhausted"
        );
    }

    #[test]
    fn recovery_block_roundtrip_and_corruption() {
        let id = StreamBlockId {
            stream_id: [7; 16],
            block_index: 42,
        };
        let mut encoded = encode_block(id, b"small files together").unwrap();
        assert_eq!(
            decode_block(&encoded).unwrap(),
            (id, b"small files together".to_vec())
        );
        *encoded.last_mut().unwrap() ^= 1;
        assert_eq!(
            decode_block(&encoded).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn recovery_rejects_changed_replay() {
        let id = StreamBlockId {
            stream_id: [4; 16],
            block_index: 0,
        };
        let mut wire = RECOVERY_MAGIC.to_vec();
        wire.extend(wire_block(id, b"original"));
        wire.extend(wire_block(id, b"changed"));
        let mut stream = Some(ScriptedStream {
            input: Cursor::new(wire),
        });
        let mut output = Vec::new();
        let error =
            receive_recoverable_stream(&mut output, StreamRecoveryOptions::default(), || {
                Ok(stream.take().unwrap())
            })
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(output, b"original");
    }

    #[test]
    fn recovery_does_not_retry_destination_failure() {
        let id = StreamBlockId {
            stream_id: [5; 16],
            block_index: 0,
        };
        let mut wire = RECOVERY_MAGIC.to_vec();
        wire.extend(wire_block(id, b"data"));
        let mut stream = Some(ScriptedStream {
            input: Cursor::new(wire),
        });
        let mut connections = 0;
        let error = receive_recoverable_stream(
            &mut FailingDestination,
            StreamRecoveryOptions::default(),
            || {
                connections += 1;
                Ok(stream.take().unwrap())
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WriteZero);
        assert_eq!(connections, 1);
        FailingDestination.flush().unwrap();
    }

    #[test]
    fn recovery_does_not_retry_invalid_acknowledgement() {
        let mut connections = 0;
        let error = send_recoverable_stream(
            &mut Cursor::new(b"data"),
            StreamRecoveryOptions::default(),
            || {
                connections += 1;
                Ok(ScriptedStream {
                    input: Cursor::new(vec![0; 21]),
                })
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(connections, 1);
    }

    #[test]
    fn recovery_does_not_retry_source_failure() {
        let mut connections = 0;
        let error = send_recoverable_stream::<_, ScriptedStream>(
            &mut FailingSource,
            StreamRecoveryOptions::default(),
            || {
                connections += 1;
                Err(io::Error::other("unexpected connection"))
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(connections, 0);
    }

    #[test]
    fn recovery_accepts_empty_stream() {
        let mut wire = RECOVERY_MAGIC.to_vec();
        wire.extend_from_slice(&0_u32.to_le_bytes());
        wire.extend_from_slice(&[3; 16]);
        wire.extend_from_slice(&0_u64.to_le_bytes());
        let mut stream = Some(ScriptedStream {
            input: Cursor::new(wire),
        });
        let mut output = Vec::new();
        receive_recoverable_stream(&mut output, StreamRecoveryOptions::default(), || {
            Ok(stream.take().unwrap())
        })
        .unwrap();
        assert!(output.is_empty());
    }
}
