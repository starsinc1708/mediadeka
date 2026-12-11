use std::{
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpStream},
    time::Duration,
};

use librqbit_bencode::{BencodeDeserializer, BencodeValue, ByteBuf};
use librqbit_core::{Id20, constants::CHUNK_SIZE};
use librqbit_peer_protocol::{
    Handshake, MY_EXTENDED_UT_METADATA, Message,
    extended::{
        ExtendedMessage, PeerExtendedMessageIds, handshake::ExtendedHandshake,
        ut_metadata::UtMetadata,
    },
};
use serde::Deserialize;

pub(super) const DEADLINE: Duration = Duration::from_secs(3);
const IO_TICK: Duration = Duration::from_millis(100);
const CHUNK: usize = CHUNK_SIZE as usize;
const MAX_FRAME: usize = CHUNK + 512;
const METADATA_LIMIT: usize = 256 * 1024;
const WIRE_LIMIT: usize = 384 * 1024;
const FRAME_LIMIT: usize = 96;

struct Exchange<'a> {
    stream: TcpStream,
    incoming: Vec<u8>,
    bytes_left: usize,
    frames_left: usize,
    permitted: &'a dyn Fn() -> Result<(), String>,
}

impl Exchange<'_> {
    fn read(&mut self, mut buffer: &mut [u8]) -> Result<(), String> {
        while !buffer.is_empty() {
            (self.permitted)()?;
            match self.stream.read(buffer) {
                Ok(0) => return Err("The approved peer closed the connection".into()),
                Ok(count) => buffer = &mut buffer[count..],
                Err(error) if transient(error.kind()) => (),
                Err(_) => return Err("Reading from the approved peer failed".into()),
            }
        }
        Ok(())
    }

    fn write(&mut self, mut buffer: &[u8]) -> Result<(), String> {
        while !buffer.is_empty() {
            (self.permitted)()?;
            match self.stream.write(buffer) {
                Ok(0) => return Err("The approved peer closed the connection".into()),
                Ok(count) => buffer = &buffer[count..],
                Err(error) if transient(error.kind()) => (),
                Err(_) => return Err("Writing to the approved peer failed".into()),
            }
        }
        Ok(())
    }

    fn send(
        &mut self,
        msg: ExtendedMessage<ByteBuf<'_>>,
        peer: PeerExtendedMessageIds,
    ) -> Result<(), String> {
        let mut frame = [0; 256];
        let size = Message::Extended(msg)
            .serialize(&mut frame, &|| peer)
            .map_err(|_| "Could not encode the metadata request")?;
        self.write(&frame[..size])
    }

    fn next_extension(&mut self, expected: u8) -> Result<&[u8], String> {
        loop {
            self.frames_left = self
                .frames_left
                .checked_sub(1)
                .ok_or("Too many peer frames")?;
            let mut prefix = [0; 4];
            self.read(&mut prefix)?;
            let size = u32::from_be_bytes(prefix) as usize;
            if size > MAX_FRAME {
                return Err("Peer frame exceeds the metadata size limit".into());
            }
            self.bytes_left = self
                .bytes_left
                .checked_sub(size + prefix.len())
                .ok_or("Peer exceeded the metadata traffic budget")?;
            let mut body = std::mem::take(&mut self.incoming);
            body.resize(size + prefix.len(), 0);
            body[..4].copy_from_slice(&prefix);
            self.read(&mut body[4..])?;
            self.incoming = body;
            match &self.incoming[4..] {
                [20, actual, ..] if *actual == expected => break,
                [] | [0..=3] | [4, _, _, _, _] | [5, ..] => (),
                _ => return Err("Unexpected peer message during metadata-only exchange".into()),
            }
        }
        Ok(&self.incoming)
    }
}

fn transient(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
    )
}

fn absolute_cap(handshake: &ExtendedHandshake<ByteBuf<'_>>) -> Result<usize, String> {
    let size = handshake.metadata_size.unwrap_or_default() as usize;
    if !(1..=METADATA_LIMIT).contains(&size) {
        return Err("The announced metadata size is outside pilot limits".into());
    }
    Ok(size)
}

#[derive(Deserialize)]
struct MetadataHeader {
    total_size: u32,
}

fn data_size(frame: &[u8]) -> Result<usize, String> {
    let mut reader = BencodeDeserializer::new_from_buf(&frame[6..]).with_max_depth(4);
    MetadataHeader::deserialize(&mut reader)
        .map(|header| header.total_size as usize)
        .map_err(|_| "Invalid metadata data header".into())
}

pub(super) fn fetch(
    peer: SocketAddr,
    hash: Id20,
    permitted: &dyn Fn() -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    permitted()?;
    let stream = TcpStream::connect_timeout(&peer, Duration::from_secs(1))
        .map_err(|_| "Connecting to the exact approved peer failed")?;
    if stream.peer_addr().ok() != Some(peer) {
        return Err("Connection did not reach the exact approved peer".into());
    }
    stream
        .set_read_timeout(Some(IO_TICK))
        .and_then(|_| stream.set_write_timeout(Some(IO_TICK)))
        .map_err(|_| "Could not apply metadata connection timeouts")?;
    let mut exchange = Exchange {
        stream,
        incoming: Vec::new(),
        bytes_left: WIRE_LIMIT,
        frames_left: FRAME_LIMIT,
        permitted,
    };
    let mut peer_id = [0; 20];
    getrandom::fill(&mut peer_id).map_err(|_| "Could not create an ephemeral peer ID")?;
    let mut hello = [0; 68];
    let encoded = Handshake::new(hash, Id20::new(peer_id)).serialize_unchecked_len(&mut hello);
    exchange.write(&hello[..encoded])?;
    exchange.read(&mut hello)?;
    let (remote, _) =
        Handshake::deserialize(&hello).map_err(|_| "The peer handshake is invalid")?;
    if remote.info_hash != hash || !remote.supports_extended() || remote.peer_id.0 == peer_id {
        return Err("The peer did not confirm the requested v1 metadata session".into());
    }
    let extensions = BencodeValue::Dict(
        [(
            ByteBuf(b"ut_metadata"),
            BencodeValue::Integer(i64::from(MY_EXTENDED_UT_METADATA)),
        )]
        .into(),
    );
    let hello = BencodeValue::Dict([(ByteBuf(b"m"), extensions)].into());
    exchange.send(
        ExtendedMessage::Dyn(0, hello),
        PeerExtendedMessageIds::default(),
    )?;
    let remote = exchange.next_extension(0)?;
    let Ok((Message::Extended(ExtendedMessage::Handshake(handshake)), _)) =
        Message::deserialize(remote, &[])
    else {
        return Err("The metadata extension handshake is invalid".into());
    };
    let remote = PeerExtendedMessageIds {
        ut_metadata: Some(
            handshake
                .m
                .ut_metadata
                .filter(|&id| id > 0)
                .ok_or("The peer does not provide metadata")?,
        ),
        ut_pex: None,
    };
    let size = absolute_cap(&handshake)?;
    let mut info = vec![0; size];
    for (number, target) in info.chunks_mut(CHUNK).enumerate() {
        exchange.send(
            ExtendedMessage::UtMetadata(UtMetadata::Request(number as u32)),
            remote,
        )?;
        let frame = exchange.next_extension(MY_EXTENDED_UT_METADATA)?;
        let Ok((Message::Extended(ExtendedMessage::UtMetadata(reply)), _)) =
            Message::deserialize(frame, &[])
        else {
            return Err("The metadata reply is invalid".into());
        };
        match reply {
            UtMetadata::Data(data)
                if data.piece() as usize == number && data.len() == target.len() =>
            {
                if data_size(frame)? != size {
                    return Err("The metadata size changed during transfer".into());
                }
                data.copy_to_slice(target);
            }
            UtMetadata::Reject(_) => {
                return Err("The approved peer rejected a metadata request".into());
            }
            _ => return Err("The reply does not match the requested metadata block".into()),
        }
    }
    permitted()?;
    Ok(info)
}
