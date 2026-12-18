use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Cursor, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};
use tokio::sync::Mutex;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ, FILE_SHARE_WRITE,
};

pub(super) const MAX: usize = 8 * 1024 * 1024;

pub(super) struct Image {
    pub group: char,
    pub hash: String,
    pub failure: Mutex<Option<Instant>>,
    io: std::sync::Mutex<()>,
    ready: AtomicBool,
}

impl Image {
    pub fn new(group: char, hash: &str) -> Self {
        Self {
            group,
            hash: hash.into(),
            failure: Mutex::new(None),
            io: std::sync::Mutex::new(()),
            ready: AtomicBool::new(false),
        }
    }

    pub fn path(&self) -> String {
        format!("{}/{}.webp", self.group, self.hash)
    }

    pub fn ready(&self) -> bool {
        self.ready.load(Ordering::Relaxed)
    }

    pub fn valid(&self, data: &[u8]) -> bool {
        valid_webp(&self.hash, data)
    }
}

pub(super) fn valid_webp(hash: &str, data: &[u8]) -> bool {
    data.len() >= 20
        && data.len() <= MAX
        && &data[..4] == b"RIFF"
        && &data[8..12] == b"WEBP"
        && matches!(&data[12..16], b"VP8 " | b"VP8X" | b"VP8L")
        && u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize == data.len() - 8
        && format!("{:x}", Sha256::digest(data)) == hash
}

fn pin(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(file)
}

pub(super) struct Cache {
    pub(super) dir: PathBuf,
    _pins: [File; 2],
}

impl Cache {
    pub fn open(root: &Path) -> io::Result<Self> {
        let root_pin = pin(root)?;
        let dir = root.join("images");
        if let Err(e) = fs::create_dir(&dir) {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(e);
            }
        }
        Ok(Self {
            _pins: [root_pin, pin(&dir)?],
            dir,
        })
    }

    fn path(&self, image: &Image) -> PathBuf {
        self.dir.join(format!("{}.webp", image.hash))
    }

    pub fn read(&self, image: &Image) -> Option<Vec<u8>> {
        let _guard = image.io.lock().ok()?;
        let data = self.read_verified(image);
        image.ready.store(data.is_some(), Ordering::Relaxed);
        data
    }

    fn read_verified(&self, image: &Image) -> Option<Vec<u8>> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path(image))
            .ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file()
            || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || meta.len() > MAX as u64
        {
            return None;
        }
        let mut data = Vec::with_capacity(meta.len() as usize);
        file.take(MAX as u64 + 1).read_to_end(&mut data).ok()?;
        image.valid(&data).then_some(data)
    }

    pub fn store(&self, image: &Image, data: &[u8]) -> io::Result<()> {
        let _guard = image.io.lock().map_err(|_| io::ErrorKind::Other)?;
        if !image.valid(data) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut temp = tempfile::NamedTempFile::new_in(&self.dir)?;
        temp.write_all(data)?;
        temp.persist(self.path(image))?;
        image.ready.store(true, Ordering::Relaxed);
        Ok(())
    }

    // Only read exact members from the signed allow-list. Never extract a ZIP path to disk.
    pub fn unpack(&self, data: Vec<u8>, images: &[Arc<Image>]) -> Option<()> {
        let mut zip = zip::ZipArchive::new(Cursor::new(data)).ok()?;
        for image in images {
            if self.read(image).is_some() {
                continue;
            }
            let file = zip.by_name(&image.path()).ok()?;
            if file.size() > MAX as u64 {
                return None;
            }
            let mut bytes = Vec::new();
            file.take(MAX as u64 + 1).read_to_end(&mut bytes).ok()?;
            self.store(image, &bytes).ok()?;
        }
        Some(())
    }
}
