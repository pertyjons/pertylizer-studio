use super::*;
use rustix::pipe::{fcntl_setpipe_size, pipe};

#[test]
fn actual_write_progress_does_not_restart_the_stall_deadline() -> Result<(), Error> {
    let (input, _peer) = pipe()?;
    let (read, output) = pipe()?;
    let size = fcntl_setpipe_size(&output, 4096)?;
    prepare(&output)?;
    let mut connection = Connection {
        input: BufReader::new(File::from(input)),
        output: File::from(output),
    };
    let mut read = File::from(read);
    let start = Instant::now();
    let writer = std::thread::spawn(move || {
        let result = connection.write(&vec![1; size * 3]);
        (result, start.elapsed())
    });
    // Drain one complete pipe buffer two seconds into a single write.
    // Leave the next buffer in the pipe so the last part cannot drain.
    std::thread::sleep(Duration::from_secs(2));
    read.read_exact(&mut vec![0; size])?;
    let (result, elapsed) = writer.join().map_err(|_| "Writer panicked")?;
    assert_eq!(result.unwrap_err().to_string(), "Local MCP output stalled");
    assert_eq!(rustix::io::ioctl_fionread(&read)?, u64::try_from(size)?);
    assert!(
        elapsed >= STALL && elapsed < STALL + Duration::from_secs(1),
        "{elapsed:?}"
    );
    Ok(())
}

#[test]
fn short_write_keeps_the_whole_frame_and_oversized_errors_keep_the_id() -> Result<(), Error> {
    let (input, _peer) = pipe()?;
    let (read, output) = pipe()?;
    fcntl_setpipe_size(&output, 4096)?;
    prepare(&output)?;
    let mut connection = Connection {
        input: BufReader::new(File::from(input)),
        output: File::from(output),
    };
    let id = RequestId::Number(42);
    let frame = |n| {
        encode(
            Output::error(
                rmcp::ErrorData::internal_error("z".repeat(n), None),
                Some(id.clone()),
            ),
            id.clone(),
            OUTPUT,
        )
    };
    let reply = frame(OUTPUT - 512)?;
    assert!(reply.len() > 4096 && reply.len() <= OUTPUT);
    let mut received = vec![0; reply.len()];
    std::thread::scope(|scope| -> Result<(), Error> {
        let drain = scope.spawn(|| File::from(read).read_exact(&mut received));
        connection.write(&reply)?;
        drop(connection);
        drain.join().map_err(|_| "Pipe reader panicked")??;
        Ok(())
    })?;
    assert_eq!(received, reply);
    let refused = frame(OUTPUT * 2)?;
    assert!(refused.len() <= OUTPUT);
    let response: serde_json::Value = serde_json::from_slice(&refused)?;
    assert_eq!(response["id"], 42);
    assert_eq!(response["error"]["message"], "Reply exceeds local limit");
    Ok(())
}

/// A connection and the ends that a client holds.
fn connection() -> Result<(Connection, File, File), Error> {
    let (input, peer_output) = pipe()?;
    let (peer_input, output) = pipe()?;
    prepare(&input)?;
    prepare(&output)?;
    let connection = Connection {
        input: BufReader::new(File::from(input)),
        output: File::from(output),
    };
    Ok((connection, File::from(peer_input), File::from(peer_output)))
}

#[test]
fn a_live_wait_ends_on_hangup_before_the_reply_deadline() -> Result<(), Error> {
    let (connection, reader, writer) = connection()?;
    let (_reply, results) = sync_channel(1);
    let session = Session::live(Duration::from_secs(30), OUTPUT, || {});
    let client = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop((reader, writer));
    });
    let start = Instant::now();
    let error = connection.answer(&results, &session).unwrap_err();
    assert_eq!(error.to_string(), "MCP peer disconnected");
    assert!(start.elapsed() < Duration::from_secs(5));
    client.join().map_err(|_| "Client panicked")?;
    Ok(())
}

#[test]
fn a_stalled_window_ends_the_wait_at_the_reply_deadline() -> Result<(), Error> {
    let (connection, _reader, _writer) = connection()?;
    let (_reply, results) = sync_channel(1);
    let session = Session::live(Duration::from_millis(200), OUTPUT, || {});
    let start = Instant::now();
    let error = connection.answer(&results, &session).unwrap_err();
    assert_eq!(error.to_string(), "Local MCP reply unavailable");
    assert!(start.elapsed() >= Duration::from_millis(200));
    Ok(())
}
