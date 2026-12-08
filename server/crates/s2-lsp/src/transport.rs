//! LSP messages over the Unix socket the client listens on.

use std::io::{BufReader, BufWriter, Write};
use std::os::unix::net::UnixStream;
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender};
use lsp_server::{Connection, Message};

pub struct IoThreads {
    reader: JoinHandle<()>,
    writer: JoinHandle<()>,
}

impl IoThreads {
    /// Waits until the client hung up and everything queued was written.
    pub fn join(self) {
        let _ = self.writer.join();
        let _ = self.reader.join();
    }
}

/// Reader and writer threads around a stream whose first messages were already read.
pub fn spawn_transport(
    reader: BufReader<UnixStream>,
    writer: UnixStream,
) -> std::io::Result<(Connection, IoThreads)> {
    let (incoming_sender, incoming) = crossbeam_channel::unbounded();
    let (outgoing, outgoing_receiver) = crossbeam_channel::unbounded();
    let reader = std::thread::Builder::new()
        .name("dbt-s2-lsp-read".to_string())
        .spawn(move || read_messages(reader, &incoming_sender))?;
    // Writing and dropping an answer walks its tree, a plan 1,000 steps deep included.
    let writer = std::thread::Builder::new()
        .name("dbt-s2-lsp-write".to_string())
        .stack_size(s2_sql::WORK_STACK_BYTES)
        .spawn(move || write_messages(writer, &outgoing_receiver))?;
    let connection = Connection {
        sender: outgoing,
        receiver: incoming,
    };
    Ok((connection, IoThreads { reader, writer }))
}

fn read_messages(mut reader: BufReader<UnixStream>, incoming: &Sender<Message>) {
    while let Ok(Some(message)) = Message::read(&mut reader) {
        let is_exit =
            matches!(&message, Message::Notification(note) if note.method == "exit");
        if incoming.send(message).is_err() || is_exit {
            break;
        }
    }
}

fn write_messages(stream: UnixStream, outgoing: &Receiver<Message>) {
    let mut writer = BufWriter::new(stream);
    for message in outgoing {
        if message.write(&mut writer).is_err() || writer.flush().is_err() {
            break;
        }
    }
    let _ = writer.get_ref().shutdown(std::net::Shutdown::Write);
}
