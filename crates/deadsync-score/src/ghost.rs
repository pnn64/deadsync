//! Arrow Cloud compatible, per-chart score histories stored with a local profile.
use deadlib_serialize::{
    json::{self, Encode, Writer},
    json_decode_struct, json_field,
};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GhostData {
    pub itg: Vec<f64>,
    pub ex: Vec<f64>,
    pub hard_ex: Vec<f64>,
}

json_decode_struct!(impl<'a> GhostData, "GhostData", {
    itg: default => "itg",
    ex: default => "ex",
    hard_ex: default => "hard_ex",
});

impl Encode for GhostData {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("itg"), &self.itg);
            object.field_name(json_field!("ex"), &self.ex);
            if !self.hard_ex.is_empty() {
                object.field_name(json_field!("hard_ex"), &self.hard_ex);
            }
        });
    }
}

impl GhostData {
    pub fn into_histories(self) -> [Vec<f64>; 3] {
        [self.itg, self.ex, self.hard_ex]
    }

    /// Each scoring system keeps its own best passing run; ties keep the old run.
    pub fn update_best(&mut self, histories: &[Vec<f64>; 3]) -> bool {
        let mut changed = false;
        for (old, new) in [&mut self.itg, &mut self.ex, &mut self.hard_ex]
            .into_iter()
            .zip(histories)
        {
            if !new.is_empty()
                && (old.len() != new.len() || old.last() < new.last())
                && all_points_finite(new)
            {
                old.clone_from(new);
                changed = true;
            }
        }
        changed
    }
}

fn all_points_finite(points: &[f64]) -> bool {
    if points.first().is_some_and(|point| !point.is_finite()) {
        return false;
    }
    let (blocks, tail) = points.as_chunks::<8>();
    blocks.iter().all(|block| {
        // Evaluate independent lanes together, then short-circuit by block.
        block
            .iter()
            .fold(true, |finite, point| finite & point.is_finite())
    }) && tail.iter().all(|point| point.is_finite())
}

fn chart_path(profile_dir: &Path, chart_hash: &str) -> io::Result<PathBuf> {
    if chart_hash.is_empty() || !chart_hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid ghost chart hash",
        ));
    }
    // GhostData, two separators and the extension need at most 16 bytes.
    let capacity = profile_dir
        .as_os_str()
        .len()
        .saturating_add(chart_hash.len())
        .saturating_add(16);
    let mut path = PathBuf::with_capacity(capacity);
    path.push(profile_dir);
    path.push("GhostData");
    path.push(chart_hash);
    path.set_extension("json");
    Ok(path)
}

pub fn load(profile_dir: &Path, chart_hash: &str) -> io::Result<GhostData> {
    load_file(fs::File::open(chart_path(profile_dir, chart_hash)?)?)
}

fn load_file(file: fs::File) -> io::Result<GhostData> {
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "ghost file too large",
        ));
    }
    let data: GhostData = json::decode_slice(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if [&data.itg, &data.ex, &data.hard_ex]
        .into_iter()
        .any(|points| !all_points_finite(points))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid ghost points",
        ));
    }
    Ok(data)
}

pub fn save_best(
    profile_dir: &Path,
    chart_hash: &str,
    histories: &[Vec<f64>; 3],
) -> io::Result<bool> {
    let path = chart_path(profile_dir, chart_hash)?;
    // A corrupt history must not prevent the next valid play from repairing it.
    let mut data = match fs::File::open(&path).and_then(load_file) {
        Ok(data) => data,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidData
            ) =>
        {
            GhostData::default()
        }
        Err(error) => return Err(error),
    };
    if !data.update_best(histories) {
        return Ok(false);
    }
    fs::create_dir_all(path.parent().unwrap())?;
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, json::to_vec(&data))?;
    if let Err(error) = fs::rename(&temp, &path) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(true)
}

/// Import only validated histories; malformed files do not abort profile import.
pub fn import_directory(source_profile: &Path, destination_profile: &Path) -> io::Result<usize> {
    let entries = match fs::read_dir(source_profile.join("GhostData")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let mut imported = 0;
    for entry in entries {
        let path = entry?.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Some(hash) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let data = match load(source_profile, hash) {
            Ok(data) => data,
            Err(error) => {
                deadlib_log::warn!("Skipping ghost history {}: {error}", path.display());
                continue;
            }
        };
        imported += usize::from(save_best(
            destination_profile,
            hash,
            &data.into_histories(),
        )?);
    }
    Ok(imported)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TestDir(PathBuf);
    impl TestDir {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "deadsync-ghost-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn keeps_independent_bests_and_preserves_ties() {
        let dir = TestDir::new();
        let first = [vec![5.0, 9.0], vec![3.5, 6.0], vec![3.0, 5.0]];
        assert!(save_best(&dir.0, "abcdef12", &first).unwrap());
        let second = [vec![4.0, 8.0], vec![3.0, 6.5], vec![2.0, 5.0]];
        assert!(save_best(&dir.0, "abcdef12", &second).unwrap());
        assert_eq!(
            load(&dir.0, "abcdef12").unwrap().into_histories(),
            [first[0].clone(), second[1].clone(), first[2].clone()]
        );
        assert!(!save_best(&dir.0, "abcdef12", &second).unwrap());
    }

    #[test]
    fn imports_arrow_cloud_arrays_without_requiring_hard_ex() {
        let source = TestDir::new();
        let destination = TestDir::new();
        fs::create_dir(source.0.join("GhostData")).unwrap();
        fs::write(
            source.0.join("GhostData/abcdef12.json"),
            r#"{"itg":[5,10,10],"ex":[3.5,6.5,6.5]}"#,
        )
        .unwrap();
        fs::write(source.0.join("GhostData/deadbeef.json"), "broken").unwrap();
        fs::write(source.0.join("GhostData/not-a-hash.json"), "{}").unwrap();
        assert_eq!(import_directory(&source.0, &destination.0).unwrap(), 1);
        let data = load(&destination.0, "abcdef12").unwrap();
        assert_eq!(data.itg, [5.0, 10.0, 10.0]);
        assert_eq!(data.ex, [3.5, 6.5, 6.5]);
        assert!(data.hard_ex.is_empty());
    }

    #[test]
    fn missing_corrupt_and_invalid_histories_do_not_destroy_a_record() {
        let dir = TestDir::new();
        assert_eq!(
            load(&dir.0, "abc").unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(load(&dir.0, "../abc").is_err());
        let valid = [vec![5.0], vec![3.5], vec![3.0]];
        save_best(&dir.0, "abc", &valid).unwrap();
        assert!(
            !save_best(
                &dir.0,
                "abc",
                &[vec![f64::NAN], vec![], vec![f64::INFINITY]]
            )
            .unwrap()
        );
        assert_eq!(load(&dir.0, "abc").unwrap().into_histories(), valid);
        fs::write(dir.0.join("GhostData/abc.json"), "{").unwrap();
        assert!(save_best(&dir.0, "abc", &valid).unwrap());
        assert_eq!(load(&dir.0, "abc").unwrap().into_histories(), valid);
    }
}
