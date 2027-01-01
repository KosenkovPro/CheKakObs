use super::*;

// Keep only active clocks, never whole workspaces or media buffers. Page slots
// refer to the filtered, validated pages in this particular layout.
#[derive(Default)]
pub(crate) struct PlaybackReview {
    videos: std::collections::BTreeMap<usize, Video>,
    audio: Option<Audio>,
}

struct Audio {
    path: String,
    epoch: u64,
    segment: Option<String>,
    position: vault::AudioPosition,
}

struct Video {
    player: u64,
    portable: bool,
    epoch: u64,
    target: String,
    segment: Option<String>,
    playback: vault::VideoPlayback,
}

impl Video {
    fn continued(&self, before: &Self) -> bool {
        self.player == before.player
            && self.portable == before.portable
            && self.epoch == before.epoch
            && self.target == before.target
            && self.segment == before.segment
            && self.playback.position_ms >= before.playback.position_ms
            && vault::VideoPlayback {
                position_ms: before.playback.position_ms,
                ..self.playback
            } == before.playback
    }
}

impl PlaybackReview {
    pub(crate) fn video(
        &mut self,
        slot: usize,
        player: u64,
        portable: bool,
        epoch: u64,
        page: &vault::PageState,
        playback: vault::VideoPlayback,
    ) {
        self.videos.insert(
            slot,
            Video {
                player,
                portable,
                epoch,
                target: page.target.clone(),
                segment: page.video_time.clone(),
                playback,
            },
        );
    }

    fn retain_positions(&self, current: &Self, layout: &mut Layout) {
        for (slot, before) in &self.videos {
            if current
                .videos
                .get(slot)
                .is_some_and(|v| v.continued(before))
                && let Some(page) = layout.pages.get_mut(*slot)
            {
                page.playback = Some(before.playback);
            }
        }
        if let (Some(before), Some(now)) = (&self.audio, &current.audio)
            && now.epoch == before.epoch
            && now.path == before.path
            && now.segment == before.segment
            && now.position.advanced_from(before.position)
            && let Some(window) = layout.media_windows.get_mut(&now.path)
        {
            window.audio_position = Some(before.position);
        }
    }
}

impl Desk {
    pub(super) fn layout_for_review(
        &mut self,
        w: &Window,
        cx: &mut App,
    ) -> (Layout, PlaybackReview) {
        let mut clocks = PlaybackReview::default();
        let layout = self.capture_layout(w, cx, Some(&mut clocks));
        if let Some((path, epoch)) = self.audio.playing_source()
            && let Some(window) = layout.media_windows.get(path)
            && self
                .audio
                .current(path, window.segment().unwrap_or_default())
            && let Some(position) = window.audio_position
        {
            clocks.audio = Some(Audio {
                path: path.to_owned(),
                epoch,
                position,
                segment: window.audio_segment.clone(),
            });
        }
        (layout, clocks)
    }

    pub(super) fn reviewed_layout(
        &mut self,
        w: &Window,
        cx: &mut App,
        client: Option<&PlaybackReview>,
    ) -> Layout {
        let (mut layout, clocks) = self.layout_for_review(w, cx);
        if let Some(review) = self
            .manager
            .as_ref()
            .and_then(|m| m.replacement.as_ref())
            .or(client)
        {
            review.retain_positions(&clocks, &mut layout);
        }
        layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_continuous_playback_keeps_reviewed_video_time() {
        let video = |position_ms| Video {
            player: 12,
            portable: true,
            epoch: 7,
            target: "clip.mp4".into(),
            segment: Some("#t=1,10".into()),
            playback: vault::VideoPlayback {
                position_ms,
                volume_percent: 70,
                speed_percent: 100,
                muted: false,
            },
        };
        let before = video(2000);
        assert!(video(2500).continued(&before));
        assert!(!video(1500).continued(&before));
        // A duplicate tab, a forward seek and a backend change must not
        // inherit an older timestamp even when the path is unchanged.
        for other in [
            Video {
                player: 13,
                ..video(2500)
            },
            Video {
                epoch: 8,
                ..video(2500)
            },
            Video {
                portable: false,
                ..video(2500)
            },
            Video {
                segment: None,
                ..video(2500)
            },
            Video {
                target: "next.mp4".into(),
                ..video(2500)
            },
        ] {
            assert!(!other.continued(&before));
        }
        let mut changed = video(2500);
        changed.playback.muted = true;
        assert!(!changed.continued(&before));
    }
}
