use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use crate::{
    model_download::{self, Target},
    model_library,
    setup::Settings,
};

pub(crate) struct Request {
    repository: String,
    revision: String,
    filename: String,
    category: String,
}

impl Request {
    pub(crate) fn validate(
        repository: String,
        revision: String,
        filename: String,
        category: String,
    ) -> Result<Self, String> {
        let valid_slug = |part: &str| {
            !part.is_empty()
                && part.len() <= 96
                && !part.starts_with('.')
                && !part.ends_with('.')
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        };
        if !repository
            .split_once('/')
            .is_some_and(|(owner, name)| valid_slug(owner) && valid_slug(name))
            || revision.len() != 40
            || !revision.bytes().all(|byte| byte.is_ascii_hexdigit())
            || !model_download::supported_filename(&filename)
            || !model_download::supported_category(&category)
        {
            return Err("Use a Hugging Face owner/repository, a full commit ID, a plain .safetensors filename and a supported model category.".into());
        }
        Ok(Self {
            repository,
            revision: revision.to_ascii_lowercase(),
            filename,
            category,
        })
    }

    pub(crate) fn resolve(
        self,
        settings: &Settings,
        selected: Option<&Path>,
    ) -> Result<(String, String, Target), String> {
        let mut library = model_library::inspect(&settings.comfy_url)?;
        library.require_registered_folders()?;
        if !library.has_category(&self.category) {
            return Err("ComfyUI did not report that model category.".into());
        }
        if library.has_filename(&self.category, &self.filename) {
            return Err("A model with that filename is already installed.".into());
        }
        let root = Path::new(&settings.comfy_root).join("models");
        let path = library
            .destination_in_category(selected, &root, &self.category)?
            .join(&self.filename);
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .into();
        let info: Value = agent
            .get(format!(
                "https://huggingface.co/api/models/{}/revision/{}?blobs=true",
                self.repository, self.revision
            ))
            .header("User-Agent", "Render-Bridge")
            .call()
            .and_then(|mut response| {
                response
                    .body_mut()
                    .with_config()
                    .limit(4 * 1024 * 1024)
                    .read_json()
            })
            .map_err(|_| "Could not read public model metadata from Hugging Face.")?;
        let (size, hash, license) = self.metadata(&info)?;
        let source = format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repository, self.revision, self.filename
        );
        let name = self.filename.clone();
        let target = Target::from_download(
            self.filename,
            format!("models/{}/", self.category),
            source,
            size,
            hash,
            path,
        );
        Ok((name, license, target))
    }

    fn metadata(&self, info: &Value) -> Result<(u64, String, String), String> {
        if info["sha"].as_str() != Some(&self.revision) {
            return Err("Hugging Face returned a different model revision.".into());
        }
        let file = info["siblings"]
            .as_array()
            .and_then(|files| {
                files
                    .iter()
                    .find(|file| file["rfilename"].as_str() == Some(&self.filename))
            })
            .ok_or("The file was not found at the selected revision.")?;
        let size = file["lfs"]["size"]
            .as_u64()
            .filter(|size| *size > 0)
            .ok_or("The source did not provide a verified file size.")?;
        let hash = file["lfs"]["sha256"]
            .as_str()
            .filter(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .ok_or("The source did not provide a SHA-256 checksum.")?;
        let source_text = |key: &str| {
            info["cardData"][key].as_str().filter(|value| {
                !value.trim().is_empty()
                    && value.len() <= 200
                    && value.chars().all(|ch| {
                        !ch.is_control()
                            && !matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                    })
            })
        };
        let license = source_text("license").ok_or("The source did not state a model licence.")?;
        let license = source_text("license_name")
            .map_or_else(|| license.to_owned(), |name| format!("{license} ({name})"));
        Ok((size, hash.into(), license))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn requires_a_pinned_plain_safetensors_file_and_supported_category() {
        let sha = "1".repeat(40);
        for (repo, rev, filename, category) in [
            (
                "https://example.test",
                sha.as_str(),
                "a.safetensors",
                "loras",
            ),
            ("owner/model", "main", "a.safetensors", "loras"),
            ("owner/model", sha.as_str(), "../a.safetensors", "loras"),
            ("owner/model", sha.as_str(), "a.ckpt", "loras"),
            ("owner/model", sha.as_str(), "a.safetensors", "../loras"),
        ] {
            assert!(
                Request::validate(repo.into(), rev.into(), filename.into(), category.into())
                    .is_err()
            );
        }
        let request = Request::validate(
            "owner/model".into(),
            sha.clone(),
            "a.safetensors".into(),
            "loras".into(),
        )
        .unwrap();
        let hash = "2".repeat(64);
        let mut response = json!({"sha": sha, "cardData":{"license":"apache-2.0"}, "siblings":[{"rfilename":"a.safetensors","lfs":{"size":12,"sha256":hash}}]});
        assert_eq!(
            request.metadata(&response).unwrap(),
            (12, hash, "apache-2.0".into())
        );
        response["sha"] = json!("different");
        assert!(request.metadata(&response).is_err());
    }
}
