use super::{Decoder, VideoSound};
use vault::UiLanguage;

/// Corresponds to the most recently displayed video frame. Muting changes
/// gain only, so it never implies a missing or failed audio stream.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum AudioStatus {
    Starting,
    Active,
    NoTrack,
    Unavailable,
    NoSamples,
    DeviceError,
    DecoderError,
    Stalled,
    Ended,
}

impl AudioStatus {
    pub fn started(
        result: Result<(VideoSound, Decoder), Self>,
    ) -> (Option<(VideoSound, Decoder)>, Self) {
        match result {
            Ok(sound) => (Some(sound), Self::Starting),
            Err(status) => (None, status),
        }
    }

    pub fn output_open(self) -> bool {
        matches!(self, Self::Starting | Self::Active)
    }

    pub fn released(played: bool, device: Option<bool>, failed: bool, track: Option<bool>) -> Self {
        match device {
            Some(false) => Self::DeviceError,
            None => Self::Stalled,
            Some(true) if failed && (played || track == Some(true)) => Self::DecoderError,
            Some(true) if played => Self::Ended,
            Some(true) if track == Some(true) => Self::NoSamples,
            Some(true) => Self::Unavailable,
        }
    }

    pub fn notice(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::DeviceError => lang.text(
                "Проверьте устройство вывода звука",
                "Check the audio output device",
            ),
            Self::DecoderError => lang.text(
                "Не удалось декодировать звуковую дорожку",
                "Could not decode the audio track",
            ),
            Self::Stalled => lang.text("Вывод звука остановился", "Audio output stalled"),
            Self::NoSamples => lang.text(
                "В этом фрагменте нет звуковых данных",
                "No audio samples in this segment",
            ),
            Self::Unavailable => lang.text("Звук недоступен", "Audio unavailable"),
            Self::Starting | Self::Active | Self::NoTrack | Self::Ended => "",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::AudioStatus::*;

    #[test]
    fn distinguishes_device_failure_empty_segment_and_unknown_track() {
        assert!(Starting.output_open() && Active.output_open());
        assert!(!Ended.output_open() && !DeviceError.output_open());
        assert_eq!(
            super::AudioStatus::released(true, Some(false), true, Some(true)),
            DeviceError
        );
        assert_eq!(
            super::AudioStatus::released(true, Some(true), false, None),
            Ended
        );
        assert_eq!(
            super::AudioStatus::released(false, Some(true), false, Some(true)),
            NoSamples
        );
        assert_eq!(
            super::AudioStatus::released(false, Some(true), true, Some(true)),
            DecoderError
        );
        assert_eq!(
            super::AudioStatus::released(false, Some(true), true, None),
            Unavailable
        );
        assert_eq!(
            super::AudioStatus::released(true, None, false, Some(true)),
            Stalled
        );
    }
}
