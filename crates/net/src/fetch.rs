//! Game files: archives over HTTP, everything else over the game port's on-demand service.

use crate::World;
use lc_cache::{Archive, Archives, Assets, CacheError, FileIndex};
use lc_io::crc32;
use std::{
    fmt, fs,
    io::{self, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug)]
pub enum FetchError {
    Io(io::Error),
    Cache(CacheError),
    /// The web server did not return a usable file.
    Bad(String),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            FetchError::Io(e) => e.fmt(f),
            FetchError::Cache(e) => e.fmt(f),
            FetchError::Bad(what) => write!(f, "could not fetch {what}"),
        }
    }
}
impl std::error::Error for FetchError {}

impl From<io::Error> for FetchError {
    fn from(e: io::Error) -> Self {
        FetchError::Io(e)
    }
}
impl From<CacheError> for FetchError {
    fn from(e: CacheError) -> Self {
        FetchError::Cache(e)
    }
}

const TIMEOUT: Duration = Duration::from_secs(15);

fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    let stream = TcpStream::connect((host, port))?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    stream.set_nodelay(true)?;
    Ok(stream)
}

fn http_get(world: &World, path: &str) -> Result<Vec<u8>, FetchError> {
    let mut stream = connect(&world.host, world.web_port)?;
    // HTTP/1.0 keeps the body free of chunked encoding, and ends it by closing the connection.
    write!(stream, "GET {path} HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n\r\n", world.host)?;
    // Some servers keep the connection open all the same, so a length that they give counts too.
    let (mut response, mut buffer, mut head) = (Vec::new(), [0; 16 * 1024], None);
    loop {
        if head.is_none()
            && let Some(end) = response.windows(4).position(|w| w == b"\r\n\r\n")
        {
            let lines = String::from_utf8_lossy(&response[..end]).to_ascii_lowercase();
            head = Some((end + 4, lines.lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse::<usize>().ok())));
        }
        if let Some((start, Some(length))) = head
            && response.len() >= start + length
        {
            response.truncate(start + length);
            break;
        }
        match stream.read(&mut buffer)? {
            0 => break,
            n => response.extend_from_slice(&buffer[..n]),
        }
    }
    let (start, length) = head.ok_or_else(|| FetchError::Bad(path.into()))?;
    let cut_off = length.is_some_and(|length| response.len() < start + length);
    if cut_off || response.split(|&b| b == b' ').nth(1) != Some(b"200") {
        return Err(FetchError::Bad(path.into()));
    }
    Ok(response.split_off(start))
}

/// Verified copies of downloaded files on disk, shared by processes. Every file is checked when
/// read, so a damaged or outdated one is simply fetched again.
#[derive(Clone)]
pub struct Files(PathBuf);

impl Files {
    pub fn new(dir: impl Into<PathBuf>) -> io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        Ok(Files(dir))
    }

    fn store(&self, path: &Path, data: &[u8]) {
        // Losing the cache only costs a download. The rename keeps readers from seeing half a file.
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        let _ = path.parent().map_or(Ok(()), fs::create_dir_all);
        if fs::write(&temporary, data).and_then(|()| fs::rename(&temporary, path)).is_err() {
            let _ = fs::remove_file(&temporary);
        }
    }

    fn archive(&self, world: &World, name: &str, crc: i32) -> Result<Vec<u8>, FetchError> {
        let path = self.0.join(format!("{name}.{:08x}", crc));
        if let Some(data) = fs::read(&path).ok().filter(|d| crc32(d) == crc) {
            return Ok(data);
        }
        let data = http_get(world, &format!("/{name}{crc}"))?;
        if crc32(&data) != crc {
            return Err(FetchError::Bad(name.into()));
        }
        self.store(&path, &data);
        Ok(data)
    }

    fn path(&self, index: &FileIndex, archive: Archive, file: u16) -> PathBuf {
        self.0.join(format!("{}", archive as u8)).join(format!("{file}.{:08x}", index.checksum(archive, file).unwrap_or(0)))
    }

    /// A stored on-demand file, if there is a valid copy.
    pub fn get(&self, index: &FileIndex, archive: Archive, file: u16) -> Option<Vec<u8>> {
        fs::read(self.path(index, archive, file)).ok().filter(|d| index.verify(archive, file, d))
    }
}

/// Names of the archives in checksum order; the first slot is not used.
const ARCHIVES: [&str; 9] = ["", "title", "config", "interface", "media", "versionlist", "textures", "wordenc", "sounds"];

/// The checksums of the archives that the server has now.
pub fn load_checksums(world: &World) -> Result<[i32; 9], FetchError> {
    let crc = http_get(world, "/crc")?;
    let words: Vec<i32> = crc.as_chunks::<4>().0.iter().map(|c| i32::from_be_bytes([c[0], c[1], c[2], c[3]])).collect();
    let bad = || FetchError::Bad("checksums".into());
    let (checksums, expected) = (*words.first_chunk::<9>().ok_or_else(bad)?, *words.get(9).ok_or_else(bad)?);
    if checksums.iter().fold(1234i32, |sum, c| (sum << 1).wrapping_add(*c)) != expected {
        return Err(bad());
    }
    Ok(checksums)
}

/// Downloads what a session needs, or takes it from disk if the server still has the same.
pub fn load_assets(world: &World, files: &Files, checksums: [i32; 9]) -> Result<Assets, FetchError> {
    let get = |i: usize| files.archive(world, ARCHIVES[i], checksums[i]);
    Ok(Assets::new(Archives { checksums, config: get(2)?, interface: get(3)?, versionlist: get(5)?, wordenc: Some(get(7)?) })?)
}

/// Any other archive (`title`, `media`, `textures`, `sounds`), for a frontend.
pub fn load_archive(world: &World, files: &Files, checksums: &[i32; 9], name: &str) -> Result<Vec<u8>, FetchError> {
    let i = ARCHIVES.iter().position(|&n| n == name && !n.is_empty()).ok_or_else(|| FetchError::Bad(name.into()))?;
    files.archive(world, name, checksums[i])
}

/// Something else that the web server has, by its path. There are no checksums for these, so a copy on
/// disk counts as good.
pub fn load_public(world: &World, files: &Files, path: &str) -> Result<Vec<u8>, FetchError> {
    let copy = files.0.join(path.rsplit('/').next().unwrap_or(path));
    if let Ok(data) = fs::read(&copy) {
        return Ok(data);
    }
    let data = http_get(world, path)?;
    files.store(&copy, &data);
    Ok(data)
}

/// A blocking connection to the on-demand service.
pub struct OnDemand {
    world: World,
    files: Files,
    stream: Option<TcpStream>,
}

/// How many requests may be under way. The server queues them, so this just fills the pipe.
const WINDOW: usize = 20;

impl OnDemand {
    pub fn new(world: World, files: Files) -> Self {
        OnDemand { world, files, stream: None }
    }

    /// Gets files in any order, passing each (or `None` for one the server lacks) to `done`.
    pub fn fetch(&mut self, index: &FileIndex, wanted: &[(Archive, u16)], mut done: impl FnMut(Archive, u16, Option<Vec<u8>>)) -> Result<(), FetchError> {
        let mut left = Vec::new();
        for &(archive, file) in wanted {
            match self.files.get(index, archive, file) {
                Some(data) => done(archive, file, Some(data)),
                None => left.push((archive, file)),
            }
        }
        // The server hangs up on idle connections, so an old one gets a second chance.
        let reused = self.stream.is_some();
        match self.download(index, &mut left, &mut done) {
            Err(_) if reused => self.download(index, &mut left, &mut done),
            result => result,
        }
    }

    fn download(
        &mut self,
        index: &FileIndex,
        left: &mut Vec<(Archive, u16)>,
        done: &mut impl FnMut(Archive, u16, Option<Vec<u8>>),
    ) -> Result<(), FetchError> {
        if left.is_empty() {
            return Ok(());
        }
        let mut stream = match self.stream.take() {
            Some(s) => s,
            None => {
                let mut s = connect(&self.world.host, self.world.game_port)?;
                s.write_all(&[15])?;
                s.read_exact(&mut [0; 8])?;
                s
            }
        };
        let request = |s: &mut TcpStream, (archive, file): (Archive, u16)| s.write_all(&[archive as u8, (file >> 8) as u8, file as u8, 2]);
        let mut asked = left.len().min(WINDOW);
        for &key in &left[..asked] {
            request(&mut stream, key)?;
        }
        let mut partial: Vec<(Archive, u16, Vec<u8>, usize)> = Vec::new();
        while !left.is_empty() {
            let mut head = [0; 6];
            stream.read_exact(&mut head)?;
            let (file, size, part) = (u16::from_be_bytes([head[1], head[2]]), u16::from_be_bytes([head[3], head[4]]) as usize, head[5] as usize);
            let unexpected = || FetchError::Bad(format!("file {file} of archive {}", head[0]));
            let archive = *Archive::ALL.get(head[0] as usize).ok_or_else(unexpected)?;
            let place = left[..asked].iter().position(|&k| k == (archive, file)).ok_or_else(unexpected)?;
            let data = if size == 0 {
                None
            } else {
                let i = match partial.iter().position(|p| (p.0, p.1) == (archive, file)) {
                    Some(i) => i,
                    None => {
                        partial.push((archive, file, vec![0; size], 0));
                        partial.len() - 1
                    }
                };
                let (_, _, data, got) = &mut partial[i];
                let start = part * 500;
                let end = (start + 500).min(data.len());
                stream.read_exact(data.get_mut(start..end).ok_or_else(unexpected)?)?;
                *got += end - start;
                if *got < data.len() {
                    continue;
                }
                let data = partial.swap_remove(i).2;
                if !index.verify(archive, file, &data) {
                    return Err(unexpected());
                }
                self.files.store(&self.files.path(index, archive, file), &data);
                Some(data)
            };
            done(archive, file, data);
            left.remove(place);
            asked -= 1;
            if let Some(&key) = left.get(asked) {
                request(&mut stream, key)?;
                asked += 1;
            }
        }
        self.stream = Some(stream);
        Ok(())
    }
}
