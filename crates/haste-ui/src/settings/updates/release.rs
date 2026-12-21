use reqwest::{header::ACCEPT, redirect, Client, Response, Url};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{fs::File, time::Duration};
use tokio::io::AsyncWriteExt;

const API: &str = "https://api.github.com/repos/cloudboy-jh/haste/releases";
const MAX_ZIP: u64 = 256 * 1024 * 1024;
const INVALID: &str =
    "Incomplete or invalid GitHub release. Check again after publishing finishes.";
const MISMATCH: &str =
    "Update verification failed. Nothing was installed. Check for a fresh release.";
const NETWORK: &str = "Could not reach GitHub. Check your connection and retry.";
const STORAGE: &str = "Cannot save the update. Check free space and temporary folder permissions.";

type Hash = [u8; 32];

#[derive(Deserialize)]
struct Latest {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
    state: String,
    digest: Option<String>,
}

pub(in super::super) struct Release {
    pub(super) tag: String,
    zip: Asset,
    expected: Hash,
}

pub(in super::super) struct Package {
    pub(super) tag: String,
    // Anonymous and delete-on-close: no reusable pathname between Settings actions.
    pub(super) file: File,
    pub(super) expected: Hash,
}

fn trusted_redirect(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
        )
}

fn client() -> Result<Client, String> {
    Client::builder()
        .user_agent(concat!("Haste/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(300))
        .referer(false)
        .redirect(redirect::Policy::custom(|attempt| {
            if attempt.previous().len() == 1
                && attempt.previous()[0].path().contains("/releases/assets/")
                && trusted_redirect(attempt.url())
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|_| NETWORK.into())
}

async fn request(client: &Client, asset: Option<&Asset>) -> Result<Response, String> {
    // Never follow a URL supplied by release notes, the manifest or the asset
    // listing. Asset IDs bind downloads to the exact uploads we checked.
    let request = match asset {
        Some(asset) => client
            .get(format!("{API}/assets/{}", asset.id))
            .header(ACCEPT, "application/octet-stream"),
        None => client
            .get(format!("{API}/latest"))
            .header(ACCEPT, "application/vnd.github+json"),
    };
    let response = request.send().await.map_err(|_| NETWORK)?;
    match response.status().as_u16() {
        200 => Ok(response),
        403 | 429 => Err("GitHub denied or rate-limited the request. Try again later.".into()),
        404 => Err("No public release or asset found on GitHub. Check again later.".into()),
        code => Err(format!(
            "GitHub returned HTTP {code}. Check for updates again later."
        )),
    }
}

async fn bounded(mut response: Response, limit: u64) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
        if data.len() as u64 + chunk.len() as u64 > limit {
            return Err(INVALID.into());
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

fn hash(text: &str) -> Result<Hash, String> {
    if text.len() != 64 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(INVALID.into());
    }
    let mut bytes = [0; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        let pair = &text[i * 2..i * 2 + 2];
        *byte = u8::from_str_radix(pair, 16).map_err(|_| INVALID)?;
    }
    Ok(bytes)
}

fn checksum(manifest: &[u8], name: &str) -> Result<Hash, String> {
    let text = std::str::from_utf8(manifest).map_err(|_| INVALID)?;
    let mut found = None;
    for line in text
        .trim_start_matches('\u{feff}')
        .lines()
        .filter(|line| !line.is_empty())
    {
        let (digest, file) = line.split_once(' ').ok_or(INVALID)?;
        let file = file.strip_prefix([' ', '*']).ok_or(INVALID)?;
        let digest = hash(digest)?;
        if file == name && found.replace(digest).is_some() {
            return Err(INVALID.into());
        }
    }
    found.ok_or_else(|| INVALID.into())
}

impl Asset {
    fn verify(&self, size: u64, sha: Hash) -> Result<(), String> {
        if self.size != size {
            return Err(MISMATCH.into());
        }
        if let Some(digest) = &self.digest {
            if hash(digest.strip_prefix("sha256:").ok_or(INVALID)?)? != sha {
                return Err(MISMATCH.into());
            }
        }
        Ok(())
    }
}

impl Latest {
    fn select(
        mut self,
        current: &str,
        platform: &str,
    ) -> Result<Option<(String, Asset, Asset)>, String> {
        let version =
            Version::parse(self.tag_name.strip_prefix('v').ok_or(INVALID)?).map_err(|_| INVALID)?;
        if self.draft || self.prerelease || !version.pre.is_empty() || !version.build.is_empty() {
            return Err(INVALID.into());
        }
        if !version
            .cmp_precedence(&Version::parse(current).map_err(|_| INVALID)?)
            .is_gt()
        {
            return Ok(None);
        }
        let mut take = |name: &str, max| -> Result<Asset, String> {
            let mut matches = self
                .assets
                .iter()
                .enumerate()
                .filter(|(_, asset)| asset.name == name);
            let (index, asset) = matches.next().ok_or(INVALID)?;
            if matches.next().is_some()
                || asset.id == 0
                || asset.state != "uploaded"
                || !(1..=max).contains(&asset.size)
            {
                return Err(INVALID.into());
            }
            Ok(self.assets.swap_remove(index))
        };
        let zip = take(&format!("haste-{}-{platform}.zip", self.tag_name), MAX_ZIP)?;
        let sums = take("SHA256SUMS.txt", 64 * 1024)?;
        if zip.id == sums.id {
            return Err(INVALID.into());
        }
        Ok(Some((self.tag_name, zip, sums)))
    }
}

pub(super) async fn check() -> Result<Option<Release>, String> {
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "macos-arm64",
        ("windows", "x86_64") => "windows-x86_64",
        _ => return Err("Updates require Apple Silicon or 64-bit x86 Windows.".into()),
    };
    let client = client()?;
    let bytes = bounded(request(&client, None).await?, 1024 * 1024).await?;
    let latest: Latest = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    let Some((tag, zip, sums)) = latest.select(super::VERSION, platform)? else {
        return Ok(None);
    };
    let manifest = bounded(request(&client, Some(&sums)).await?, sums.size).await?;
    sums.verify(manifest.len() as u64, Sha256::digest(&manifest).into())?;
    let expected = checksum(&manifest, &zip.name)?;
    zip.verify(zip.size, expected)?;
    Ok(Some(Release { tag, zip, expected }))
}

impl Release {
    pub(super) fn size(&self) -> u64 {
        self.zip.size
    }

    pub(super) async fn download(self, progress: impl Fn(u8)) -> Result<Package, String> {
        let mut response = request(&client()?, Some(&self.zip)).await?;
        let mut file = tokio::fs::File::from_std(tempfile::tempfile().map_err(|_| STORAGE)?);
        let mut sha = Sha256::new();
        let mut count = 0;
        let mut last = 0;
        while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
            count += chunk.len() as u64;
            if count > self.zip.size {
                return Err(MISMATCH.into());
            }
            file.write_all(&chunk).await.map_err(|_| STORAGE)?;
            sha.update(&chunk);
            let percent = (count * 100 / self.zip.size) as u8;
            if percent != last {
                progress(percent);
                last = percent;
            }
        }
        file.flush().await.map_err(|_| STORAGE)?;
        if count != self.zip.size || Hash::from(sha.finalize()) != self.expected {
            return Err(MISMATCH.into());
        }
        Ok(Package {
            tag: self.tag,
            file: file.into_std().await,
            expected: self.expected,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> Latest {
        let asset = |id, name| Asset {
            id,
            name,
            size: 123,
            state: "uploaded".into(),
            digest: None,
        };
        Latest {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            assets: vec![
                asset(1, format!("haste-{tag}-macos-arm64.zip")),
                asset(2, format!("haste-{tag}-windows-x86_64.zip")),
                asset(3, "SHA256SUMS.txt".into()),
            ],
        }
    }

    #[test]
    fn only_newer_stable_exact_assets_are_offered() {
        let pick = |latest: Latest| latest.select("0.9.2", "macos-arm64");
        assert_eq!(pick(release("v0.10.0")).unwrap().unwrap().1.id, 1);
        assert_eq!(
            release("v0.10.0")
                .select("0.1.0", "windows-x86_64")
                .unwrap()
                .unwrap()
                .1
                .id,
            2
        );
        for tag in ["v0.9.2", "v0.8.8"] {
            assert!(pick(release(tag)).unwrap().is_none());
        }
        for tag in [
            "v1.2",
            "1.2.3",
            "v1.2.3-beta",
            "v1.2.3+local",
            "v1.2.3/../evil",
        ] {
            assert!(pick(release(tag)).is_err());
        }
        let mut latest = release("v1.0.0");
        latest.assets[1].name = latest.assets[0].name.clone();
        assert!(pick(latest).is_err());
        let mut latest = release("v1.0.0");
        latest.assets.pop();
        assert!(pick(latest).is_err());
        let mut latest = release("v1.0.0");
        latest.prerelease = true;
        assert!(pick(latest).is_err());
    }

    #[test]
    fn manifests_pin_one_exact_filename_and_must_agree_with_github() {
        let digest = "ab".repeat(32);
        let line = format!("{digest}  haste.zip\r\n");
        let manifest = format!("\u{feff}{digest} *other.zip\r\n{line}");
        let expected = checksum(manifest.as_bytes(), "haste.zip").unwrap();
        assert_eq!(expected, [0xab; 32]);
        for bad in [
            line.repeat(2),
            format!("{digest}  ../haste.zip"),
            format!("{digest}  haste.zip.exe"),
            "1234  haste.zip".into(),
        ] {
            assert!(checksum(bad.as_bytes(), "haste.zip").is_err());
        }
        let mut asset = release("v1.0.0").assets.remove(0);
        asset.digest = Some(format!("sha256:{digest}"));
        assert!(asset.verify(asset.size, [0; 32]).is_err());
        assert!(asset.verify(asset.size - 1, expected).is_err());
    }

    #[test]
    fn redirects_only_allow_github_release_storage_over_https() {
        let accepts = |url| trusted_redirect(&Url::parse(url).unwrap());
        assert!(accepts("https://release-assets.githubusercontent.com/x"));
        for url in [
            "http://objects.githubusercontent.com/x",
            "https://objects.githubusercontent.com.evil.org/x",
            "https://github.com@objects.githubusercontent.com/x",
            "https://objects.githubusercontent.com:444/x",
        ] {
            assert!(!accepts(url));
        }
    }
}
