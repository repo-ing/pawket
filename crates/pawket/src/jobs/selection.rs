//! Saved intentions contain neither signed media URLs nor HTTP inspection IDs.
use pawket_core::{Choice, Conversion, Engine, MediaFormat, MediaInfo, MediaKind, PawketError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Selection {
    QuickMp3,
    QuickOriginal,
    Exact {
        provider: String,
        format: Box<FormatIdentity>,
        #[serde(default)]
        quick_mp3: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormatIdentity {
    id: String,
    /// yt-dlp's playlist IDs contain an index, but its URL is the entry page.
    /// Hashing that page preserves entry identity even when a playlist moves.
    source_hash: String,
    audio_hash: Option<String>,
    kind: MediaKind,
    extension: String,
    mime_type: String,
    width: Option<u32>,
    height: Option<u32>,
    bitrate: Option<u64>,
    has_audio: Option<bool>,
    item: Option<u32>,
    conversion: Option<Conversion>,
    choice: Option<Choice>,
}

impl FormatIdentity {
    fn of(provider: &str, format: &MediaFormat) -> Self {
        let playlist_choice = (provider == "ytdlp")
            .then(|| format.id.strip_prefix("ytdlp-item-")?.split_once('-'))
            .flatten()
            .filter(|(index, _)| index.parse::<u32>().is_ok());
        let id = playlist_choice.map_or_else(
            || format.id.clone(),
            |(_, suffix)| format!("ytdlp-item-*-{suffix}"),
        );
        Self {
            id,
            source_hash: hash(&format.url),
            audio_hash: format.audio_source_url.as_deref().map(hash),
            kind: format.kind,
            extension: format.extension.clone(),
            mime_type: format.mime_type.clone(),
            width: format.width,
            height: format.height,
            bitrate: format.bitrate,
            has_audio: format.has_audio,
            item: if playlist_choice.is_some() {
                None
            } else {
                format.item
            },
            conversion: format.conversion,
            choice: format.choice.clone(),
        }
    }
}

impl Selection {
    pub fn capture(requested: Option<&str>, info: &MediaInfo, format: &MediaFormat) -> Self {
        match requested {
            Some("quick-mp3") if format.id == "ytdlp-quick-mp3" => Self::QuickMp3,
            Some("quick-original") if format.id == "ytdlp-quick-original" => Self::QuickOriginal,
            _ => {
                // Native audio shortcuts rename the selected ID to request
                // fast encoding. Save the original identity, not that alias.
                let quick_mp3 = requested == Some("quick-mp3") && format.id == "quick-mp3";
                let original = if quick_mp3 {
                    info.formats
                        .iter()
                        .find(|candidate| {
                            let mut original = format.clone();
                            original.id = candidate.id.clone();
                            FormatIdentity::of(&info.provider, &original)
                                == FormatIdentity::of(&info.provider, candidate)
                        })
                        .unwrap_or(format)
                } else {
                    format
                };
                Self::Exact {
                    provider: info.provider.clone(),
                    format: Box::new(FormatIdentity::of(&info.provider, original)),
                    quick_mp3,
                }
            }
        }
    }

    /// Inspect the original page on each retry. A changed/ambiguous choice
    /// requires the user to Find media and select again, never substitution.
    pub async fn resolve(
        &self,
        engine: &Engine,
        source: &str,
    ) -> Result<(MediaInfo, MediaFormat), PawketError> {
        pawket_core::validate_public_url(source)?;
        match self {
            Self::QuickMp3 => engine.audio_selection(source, false).await,
            Self::QuickOriginal => engine.audio_selection(source, true).await,
            Self::Exact { .. } => {
                let info = engine.inspect(source).await?;
                let format = self.choose(&info)?;
                Ok((info, format))
            }
        }
    }

    fn choose(&self, info: &MediaInfo) -> Result<MediaFormat, PawketError> {
        let Self::Exact {
            provider,
            format,
            quick_mp3,
        } = self
        else {
            return Err(PawketError::FormatUnavailable);
        };
        if info.provider != *provider {
            return Err(PawketError::FormatUnavailable);
        }
        let mut matching = info
            .formats
            .iter()
            .filter(|candidate| FormatIdentity::of(provider, candidate) == **format);
        let selected = matching.next().ok_or(PawketError::FormatUnavailable)?;
        if matching.next().is_some() {
            return Err(PawketError::FormatUnavailable);
        }
        let mut selected = selected.clone();
        if *quick_mp3 {
            selected.id = "quick-mp3".into();
        }
        Ok(selected)
    }
}

fn hash(value: &str) -> String {
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn media() -> MediaInfo {
        MediaInfo {
            source_url: "https://www.youtube.com/playlist?list=fixture".into(),
            provider: "ytdlp".into(),
            formats: vec![MediaFormat {
                id: "ytdlp-item-2-mp3-128".into(),
                url: "https://www.youtube.com/watch?v=abcdefghijk".into(),
                item: Some(2),
                kind: MediaKind::Audio,
                extension: "mp3".into(),
                conversion: Some(Conversion::Mp3),
                bitrate: Some(128000),
                ..MediaFormat::default()
            }],
            ..MediaInfo::default()
        }
    }

    #[test]
    fn reordered_playlist_follows_entry_identity_not_its_old_index() {
        let mut info = media();
        let saved = Selection::capture(None, &info, &info.formats[0]);
        let mut wrong = info.formats[0].clone();
        wrong.url = "https://www.youtube.com/watch?v=anotheritem".into();
        info.formats[0].id = "ytdlp-item-7-mp3-128".into();
        info.formats[0].item = Some(7);
        info.formats.insert(0, wrong);
        assert_eq!(saved.choose(&info).unwrap().item, Some(7));
        info.formats.pop();
        assert!(saved.choose(&info).is_err());
    }

    #[test]
    fn selection_rejects_different_provider_quality_and_media() {
        let info = media();
        let saved = Selection::capture(None, &info, &info.formats[0]);
        for change in 0..4 {
            let mut changed = info.clone();
            match change {
                0 => changed.provider = "other".into(),
                1 => changed.formats[0].bitrate = Some(320000),
                2 => changed.formats[0].url.push_str("changed"),
                _ => changed.formats.push(changed.formats[0].clone()),
            }
            assert!(saved.choose(&changed).is_err());
        }
    }

    #[test]
    fn native_source_order_cannot_silently_select_another_media_file() {
        let mut info = media();
        info.provider = "html_media".into();
        info.formats[0].id = "source-2".into();
        info.formats[0].url = "https://cdn.example.com/signed.mp4?token=secret".into();
        let saved = Selection::capture(Some("plan_temporary_0"), &info, &info.formats[0]);
        let json = serde_json::to_string(&saved).unwrap();
        assert!(
            !json.contains("token=secret")
                && !json.contains("cdn.example")
                && !json.contains("plan_temporary")
        );
        info.formats[0].url = "https://cdn.example.com/different.mp4?token=secret".into();
        assert!(saved.choose(&info).is_err());
    }

    #[test]
    fn quick_shortcuts_preserve_intent_instead_of_temporary_result_details() {
        let mut info = media();
        info.formats[0].id = "ytdlp-quick-mp3".into();
        assert!(matches!(
            Selection::capture(Some("quick-mp3"), &info, &info.formats[0]),
            Selection::QuickMp3
        ));
        info.formats[0].id = "ytdlp-quick-original".into();
        assert!(matches!(
            Selection::capture(Some("quick-original"), &info, &info.formats[0]),
            Selection::QuickOriginal
        ));
    }

    #[test]
    fn quick_playlist_and_native_shortcuts_preserve_the_original_item() {
        let mut info = media();
        let saved = Selection::capture(Some("quick-mp3"), &info, &info.formats[0]);
        info.formats[0].url = "https://www.youtube.com/watch?v=differentid".into();
        assert!(
            saved.choose(&info).is_err(),
            "quick playlist retry must not select the new first item"
        );
        let mut info = media();
        info.provider = "html_media".into();
        info.formats[0].id = "source-1-as-mp3-128".into();
        let mut quick = info.formats[0].clone();
        quick.id = "quick-mp3".into();
        let saved = Selection::capture(Some("quick-mp3"), &info, &quick);
        assert_eq!(saved.choose(&info).unwrap().id, "quick-mp3");
        info.formats[0].url.push_str("changed");
        assert!(saved.choose(&info).is_err());
    }
}
