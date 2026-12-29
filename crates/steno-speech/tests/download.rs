//! Getting model files, from a server on this machine that can break off halfway.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    ops::ControlFlow::{Break, Continue},
};

use steno_speech::{Error, ModelFile, download};

const CONTENT: &[u8] = b"weights of a model";
const SHA256: &str = "ca61ce52a25a9f04bf2df801143a4c2d6bfe8a59e3b3ebf17ffa2cbb915c146e";

/// Answers one request per item, and sends at most that many bytes of what was asked for.
fn serve(limits: &'static [usize]) -> &'static str {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/model", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for limit in limits {
            let (mut socket, _) = listener.accept().unwrap();
            let request = BufReader::new(socket.try_clone().unwrap()).lines().map_while(Result::ok);
            let mut from = 0;
            for line in request.take_while(|line| !line.is_empty()) {
                if let Some(range) = line.to_lowercase().strip_prefix("range: bytes=") {
                    from = range.trim_end_matches('-').parse().unwrap();
                }
            }
            let rest = &CONTENT[from..];
            write!(socket, "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\n\r\n", rest.len()).unwrap();
            socket.write_all(&rest[..rest.len().min(*limit)]).unwrap();
        }
    });
    url.leak()
}

fn file(url: &'static str, sha256: &'static str) -> ModelFile {
    ModelFile { name: "model.gguf", url, bytes: CONTENT.len() as u64, sha256 }
}

#[test]
fn goes_on_where_a_broken_download_stopped() {
    let folder = tempfile::tempdir().unwrap();
    let file = file(serve(&[7, usize::MAX]), SHA256);

    assert!(download(&file, folder.path(), |_| Continue(())).is_err());
    assert!(!folder.path().join("model.gguf").exists(), "half a file must not look complete");

    let mut seen = Vec::new();
    let path = download(&file, folder.path(), |bytes| {
        seen.push(bytes);
        Continue(())
    })
    .unwrap();
    assert_eq!(fs::read(path).unwrap(), CONTENT);
    assert_eq!((seen.first(), seen.last()), (Some(&7), Some(&(CONTENT.len() as u64))));
}

#[test]
fn can_be_stopped_and_goes_on_later() {
    let folder = tempfile::tempdir().unwrap();
    let file = file(serve(&[usize::MAX, usize::MAX]), SHA256);
    let stopped = download(&file, folder.path(), |bytes| if bytes > 0 { Break(()) } else { Continue(()) });
    assert!(matches!(stopped, Err(Error::Stopped)));
    // Everything had arrived, so there is nothing left to ask for.
    assert_eq!(fs::read(download(&file, folder.path(), |_| Break(())).unwrap()).unwrap(), CONTENT);
}

#[test]
fn throws_away_a_file_with_the_wrong_hash() {
    let folder = tempfile::tempdir().unwrap();
    let result = download(&file(serve(&[usize::MAX]), "00"), folder.path(), |_| Continue(()));
    assert!(matches!(result, Err(Error::Damaged("model.gguf"))));
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
}
