use super::*;

// A tiny pinned LFS object exercises the real hashing, cache and publication
// paths without a network request, a native decoder, or the user's model store.
fn verifier() -> Verifier {
    Verifier::new(
        3,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    )
}

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let root = env::temp_dir().join(format!("haste-voice-{}", HistoryEntry::new_id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn locations(&self) -> Locations {
        Locations {
            data: self.0.join("haste"),
            hex: Some(self.0.join("hex/models")),
            hubs: vec![self.0.join("hub")],
        }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put(path: &Path, content: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

#[test]
fn selected_file_survives_restart_and_bad_reselection_but_not_reset() {
    let dir = Sandbox::new();
    let locations = dir.locations();
    let chosen = dir.0.join("other folder/renamed.gguf");
    let bad = dir.0.join("other folder").join(MODEL_FILENAME);
    let mut verify = verifier();
    put(&chosen, b"abc");
    put(&bad, b"abd");
    put(&locations.destination(), b"abc");
    let selected = locations
        .locate(chosen.parent().unwrap(), &mut verify)
        .unwrap();
    assert_eq!(selected.path, chosen);
    assert!(locations.locate(&bad, &mut verify).is_err());
    let mut restarted = verifier();
    assert_eq!(locations.discover(&mut restarted).path, chosen);
    assert_eq!(
        locations.reset(&mut restarted).unwrap().path,
        locations.destination()
    );
    assert_eq!(fs::read(chosen).unwrap(), b"abc");
    assert_eq!(fs::read(bad).unwrap(), b"abd");
}

#[test]
fn corrupt_local_file_falls_back_to_hex_then_hf_blob_and_snapshot_in_place() {
    let dir = Sandbox::new();
    let locations = dir.locations();
    let mut verify = verifier();
    let own = locations.destination();
    let hex = locations.hex.as_ref().unwrap().join(MODEL_FILENAME);
    let repo = locations.hubs[0].join(HF_REPO);
    let blob = repo.join("blobs").join(SHA256);
    let snapshot = repo.join("snapshots/revision").join(MODEL_FILENAME);
    put(&own, b"abd");
    put(&hex, b"abc");
    put(&blob, b"abc");
    put(&snapshot, b"abc");
    assert_eq!(locations.discover(&mut verify).path, hex);
    fs::remove_file(&hex).unwrap();
    assert_eq!(locations.discover(&mut verify).path, blob);
    put(&blob, b"truncated LFS object");
    assert_eq!(locations.discover(&mut verify).path, snapshot);
    assert_eq!(fs::read(&own).unwrap(), b"abd");
    assert_eq!(fs::read(&blob).unwrap(), b"truncated LFS object");
    fs::remove_file(snapshot).unwrap();
    let unavailable = locations.discover(&mut verify);
    assert!(!unavailable.status().installed);
    assert!(unavailable.into_model().unwrap_err().fix.is_some());
}

#[test]
fn same_length_replacement_with_original_mtime_cannot_use_the_warm_cache() {
    let dir = Sandbox::new();
    let locations = dir.locations();
    let path = locations.destination();
    let mut verify = verifier();
    put(&path, b"abc");
    let modified = path.metadata().unwrap().modified().unwrap();
    let original = locations.discover(&mut verify).into_model().unwrap().0;
    let replacement = dir.0.join("replacement");
    for content in [b"xyz", b"abc"] {
        let mut file = File::create(&replacement).unwrap();
        file.write_all(content).unwrap();
        file.set_modified(modified).unwrap();
        drop(file);
        fs::rename(&replacement, &path).unwrap();
        let result = locations.discover(&mut verify).into_model();
        if content == b"xyz" {
            assert!(result.is_err());
        } else {
            assert_ne!(result.unwrap().0, original);
        }
    }
}

#[test]
fn missing_selection_is_recoverable_without_writing_or_downloading_a_model() {
    let dir = Sandbox::new();
    let locations = dir.locations();
    let path = dir.0.join("external.gguf");
    let mut verify = verifier();
    put(&path, b"abc");
    locations.locate(&path, &mut verify).unwrap();
    fs::remove_file(&path).unwrap();
    let missing = locations.discover(&mut verify);
    assert_eq!(missing.path, path);
    assert!(!missing.status().installed);
    assert!(missing.status().size_bytes.is_none());
    assert!(missing.into_model().unwrap_err().fix.is_some());
    assert!(!locations.destination().exists());
    put(&path, b"abc");
    assert!(locations.discover(&mut verify).status().installed);
}

#[test]
fn failed_download_never_replaces_a_file_and_partial_is_cleaned_up() {
    let dir = Sandbox::new();
    let locations = dir.locations();
    let mut verify = verifier();
    let dest = locations.destination();
    put(&dest, b"old");
    for invalid in [&b"ab"[..], b"abd"] {
        let (pending, mut file) = Pending::create(&dest).unwrap();
        file.write_all(invalid).unwrap();
        drop(file);
        assert!(download::publish(&locations, &pending.0, &mut verify).is_err());
        let path = pending.0.clone();
        drop(pending);
        assert!(!path.exists());
        assert_eq!(fs::read(&dest).unwrap(), b"old");
    }
    let (pending, mut file) = Pending::create(&dest).unwrap();
    file.write_all(b"abc").unwrap();
    drop(file);
    download::publish(&locations, &pending.0, &mut verify).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), b"abc");
    assert!(!pending.0.exists());
}

#[test]
fn concurrent_shared_install_wins_even_if_download_already_started() {
    let dir = Sandbox::new();
    let locations = dir.locations();
    let hex = locations.hex.as_ref().unwrap().join(MODEL_FILENAME);
    let mut verify = verifier();
    let (pending, mut file) = Pending::create(&locations.destination()).unwrap();
    file.write_all(b"abc").unwrap();
    drop(file);
    put(&hex, b"abc");
    download::publish(&locations, &pending.0, &mut verify).unwrap();
    assert!(!locations.destination().exists());
    assert_eq!(locations.discover(&mut verify).path, hex);
    assert_eq!(fs::read(hex).unwrap(), b"abc");
}

#[test]
fn redirected_haste_data_cannot_replace_a_damaged_shared_model() {
    let dir = Sandbox::new();
    let mut locations = dir.locations();
    locations.data = dir.0.join("hex");
    let dest = locations.destination();
    put(&dest, b"old");
    let pending = dir.0.join("download.partial");
    put(&pending, b"abc");
    assert!(download::publish(&locations, &pending, &mut verifier()).is_err());
    assert_eq!(fs::read(dest).unwrap(), b"old");
}

#[test]
fn explicit_engine_path_rejects_an_incompatible_file_instead_of_falling_back() {
    let dir = Sandbox::new();
    let path = dir.0.join(MODEL_FILENAME);
    put(&path, b"GGUF");
    let error = resolve(Some(path.clone())).unwrap_err();
    assert!(error.message.contains(&path.display().to_string()));
    assert!(error.fix.is_some());
}
