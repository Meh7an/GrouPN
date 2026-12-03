use std::{env, error::Error, fs, io::Read, net::TcpListener, path::Path, process::ExitCode};

use clienthello_dump::{
    hello::{self, ClientHello},
    ja4,
};

const RECORD_HEADER_LEN: usize = 5;
const USAGE: &str = "usage:\n  clienthello-dump listen <addr:port> <out.bin>\n  \
                     clienthello-dump show <record.bin>...\n  \
                     clienthello-dump raw <record.bin>...";

type CliResult = Result<(), Box<dyn Error>>;

fn listen(addr: &str, out: &Path) -> CliResult {
    let listener = TcpListener::bind(addr)?;
    println!("listening on {addr}; point one client at it");
    let (mut stream, peer) = listener.accept()?;
    let mut record = vec![0; RECORD_HEADER_LEN];
    stream.read_exact(&mut record)?;
    let body_len = usize::from(u16::from_be_bytes([record[3], record[4]]));
    record.resize(RECORD_HEADER_LEN + body_len, 0);
    stream.read_exact(&mut record[RECORD_HEADER_LEN..])?;
    drop(stream);
    fs::write(out, &record)?;
    println!(
        "saved {} bytes from {peer} to {}",
        record.len(),
        out.display()
    );
    report(&hello::parse_record(&record)?);
    Ok(())
}

fn show(paths: &[String]) -> CliResult {
    for path in paths {
        println!("== {path}");
        report(&hello::parse_record(&fs::read(path)?)?);
    }
    Ok(())
}

fn raw(paths: &[String]) -> CliResult {
    const SHOWN_IN_FULL: usize = 256;
    const SHOWN_EDGE: usize = 68;
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|byte| format!("{byte:02x}")).collect() };
    for path in paths {
        let record = fs::read(path)?;
        let hello = hello::parse_record(&record)?;
        println!("== {path}");
        println!("record_version: {:02x}{:02x}", record[1], record[2]);
        for ext in &hello.extensions {
            let data = &ext.data;
            let shown = if data.len() <= SHOWN_IN_FULL {
                hex(data)
            } else {
                let tail = &data[data.len() - SHOWN_EDGE..];
                format!("{}...{}", hex(&data[..SHOWN_EDGE]), hex(tail))
            };
            println!("{:04x} len {:4}: {shown}", ext.kind, data.len());
        }
    }
    Ok(())
}

fn hex_with_grease(values: &[u16]) -> String {
    values
        .iter()
        .map(|value| {
            if ja4::is_grease(*value) {
                "grease".to_owned()
            } else {
                format!("{value:04x}")
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn report(hello: &ClientHello) {
    let order: Vec<u16> = hello.extensions.iter().map(|ext| ext.kind).collect();
    let shares: Vec<String> = hello
        .key_shares()
        .iter()
        .map(|(group, len)| format!("{group:04x}/{len}"))
        .collect();
    println!("ja4_a:           {}", ja4::ja4_a(hello));
    println!("ja4_r:           {}", ja4::ja4_r(hello));
    println!(
        "sni:             {}",
        hello.server_name().unwrap_or_default()
    );
    println!("alpn:            {}", hello.alpn().join(","));
    println!("session_id_len:  {}", hello.session_id_len);
    println!("cipher_suites:   {}", hex_with_grease(&hello.cipher_suites));
    println!("extension_order: {}", hex_with_grease(&order));
    println!(
        "versions:        {}",
        hex_with_grease(&hello.supported_versions())
    );
    println!(
        "groups:          {}",
        hex_with_grease(&hello.supported_groups())
    );
    println!("key_shares:      {}", shares.join(","));
    println!(
        "signature_algs:  {}",
        hex_with_grease(&hello.signature_algorithms())
    );
}

fn run(args: &[String]) -> CliResult {
    match args {
        [command, addr, out] if command == "listen" => listen(addr, Path::new(out)),
        [command, paths @ ..] if command == "show" && !paths.is_empty() => show(paths),
        [command, paths @ ..] if command == "raw" && !paths.is_empty() => raw(paths),
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
