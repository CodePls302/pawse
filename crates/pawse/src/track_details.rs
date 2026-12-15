//! The track details dialog, opened from the track menu: what the library knows about a
//! track, plus what only its file can tell (codec, sample rate, bit depth, size), read on
//! the background executor after the dialog is open.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use audio_common::AudioSource;
use audio_decoder::{Codec, Decoder};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, ClipboardItem, Context, FontWeight, Image, IntoElement, ParentElement, Render,
    SharedString, Styled, Task, Window, div, px, rems,
};
use gpui_component::{
    Icon, WindowExt,
    button::{Button, ButtonVariants},
    dialog::{Cancel, DialogFooter},
    h_flex,
    notification::Notification,
    v_flex,
};
use music_library::Track;
use ui_components::cover_thumb::cover_thumb;
use ui_resources::i18n::track_menu_strings;

use crate::localization::tr;
use crate::servers::ServerKind;
use crate::services::Services;
use crate::theme_colors::Colors;
use crate::track_list::fmt_duration;

const DIALOG_WIDTH: f32 = 520.;
const COVER_SIZE: f32 = 64.;
const LABEL_WIDTH: f32 = 8.5;

pub fn open(track: Rc<Track>, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| TrackDetails::new(&track, cx));
    let path = track
        .local_file()
        .map(|path| SharedString::from(path.to_string_lossy().into_owned()));
    window.open_dialog(cx, move |dialog, _, _| {
        let path = path.clone();
        let footer = DialogFooter::new()
            .children(path.map(|path| {
                Button::new("track-details-copy-path")
                    .icon(Icon::default().path("icons/copy.svg"))
                    .label(track_menu_strings().copy_path.clone())
                    .on_click(move |_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(path.to_string()));
                        window.push_notification(
                            Notification::success(tr().copied_to_clipboard.clone()),
                            cx,
                        );
                    })
            }))
            .child(
                Button::new("track-details-close")
                    .label(tr().close_window.clone())
                    .primary()
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx)),
            );
        dialog
            .w(px(DIALOG_WIDTH))
            .title(track_menu_strings().details_title.clone())
            .child(view.clone())
            .footer(footer)
    });
}

/// What the file says about itself; `None` fields were not readable.
#[derive(Default)]
struct Probe {
    codec: Option<Codec>,
    sample_rate: Option<u32>,
    bit_depth: Option<u8>,
    dsd_rate: Option<u32>,
    size: Option<u64>,
}

fn probe(path: &Path) -> Probe {
    let size = std::fs::metadata(path).ok().map(|meta| meta.len());
    let Ok(decoder) = Decoder::open(path) else {
        return Probe {
            size,
            ..Probe::default()
        };
    };
    let params = decoder.params();
    Probe {
        codec: Some(decoder.codec()),
        sample_rate: Some(params.sample_rate).filter(|rate| *rate > 0),
        bit_depth: Some(params.bit_depth).filter(|depth| *depth > 0),
        dsd_rate: params.dsd_rate,
        size,
    }
}

struct TrackDetails {
    title: SharedString,
    artists: SharedString,
    cover: Option<Arc<Image>>,
    /// Library facts, in display order; empty values are left out.
    tags: Vec<(SharedString, SharedString)>,
    duration: SharedString,
    bitrate: Option<u32>,
    /// The file extension (local) or the server's suffix, upper-cased: the format until the
    /// probe names the codec.
    suffix: Option<String>,
    is_cue: bool,
    source: SharedString,
    location: Option<SharedString>,
    remote_size: Option<u64>,
    probe: Option<Probe>,
    _probe_task: Option<Task<()>>,
}

impl TrackDetails {
    fn new(track: &Track, cx: &mut Context<Self>) -> Self {
        let s = track_menu_strings();
        let services = cx.global::<Services>();
        let library = services.library.clone();
        let cover = services
            .cover_art_cache
            .borrow_mut()
            .get_small(track.cover_art_id, &library);
        let artists = library.track_artists(track.id).join(", ");
        let (album, album_artists, genres) = match track.album_id {
            Some(id) => (
                library.album_title(id).unwrap_or_default(),
                library.album_artists(id).join(", "),
                library.album_genres(id).join(", "),
            ),
            None => Default::default(),
        };
        let number = |n: Option<i32>| n.filter(|n| *n > 0).map(|n| n.to_string());
        let tags = [
            (tr().tag_album.clone(), Some(album)),
            (tr().tag_album_artists.clone(), Some(album_artists)),
            (tr().tag_track_number.clone(), number(track.track_number)),
            (
                tr().tag_disc_number.clone(),
                number(Some(track.disc_number)),
            ),
            (tr().tag_year.clone(), number(track.year)),
            (tr().tag_genres.clone(), Some(genres)),
        ]
        .into_iter()
        .filter_map(|(label, value)| {
            value
                .filter(|value| !value.is_empty())
                .map(|value| (label, value.into()))
        })
        .collect();

        let (source, location, suffix, remote_size, probe_task) = match track.local_file() {
            Some(path) => {
                let path = PathBuf::from(path);
                let suffix = path
                    .extension()
                    .map(|ext| ext.to_string_lossy().to_ascii_uppercase());
                let location = Some(path.to_string_lossy().into_owned().into());
                let task = Some(Self::start_probe(path, cx));
                (s.local_file.clone(), location, suffix, None, task)
            }
            None => {
                let remote = track.remote();
                let source = remote
                    .as_ref()
                    .and_then(|remote| server_title(&library.sources(), remote.source_id))
                    .unwrap_or_else(|| tr().unknown.clone());
                let size = remote.as_ref().and_then(|remote| {
                    library
                        .remote_file_sizes(remote.source_id, std::slice::from_ref(&remote.key))
                        .get(&remote.key)
                        .and_then(|size| u64::try_from(*size).ok())
                });
                let suffix = remote
                    .map(|remote| remote.suffix.to_ascii_uppercase())
                    .filter(|suffix| !suffix.is_empty());
                (source, None, suffix, size, None)
            }
        };

        Self {
            title: track.title.clone().into(),
            artists: artists.into(),
            cover,
            tags,
            duration: fmt_duration(track.duration_ms),
            bitrate: track.bitrate.filter(|kbps| *kbps > 0),
            suffix,
            is_cue: track.is_cue,
            source,
            location,
            remote_size,
            probe: None,
            _probe_task: probe_task,
        }
    }

    fn start_probe(path: PathBuf, cx: &mut Context<Self>) -> Task<()> {
        let probed = cx.background_spawn(async move { probe(&path) });
        cx.spawn(async move |this, cx| {
            let probed = probed.await;
            let _ = this.update(cx, |this, cx| {
                this.probe = Some(probed);
                cx.notify();
            });
        })
    }

    fn file_rows(&self) -> Vec<(SharedString, SharedString)> {
        let s = track_menu_strings();
        let probe = self.probe.as_ref();
        let codec = probe.and_then(|p| p.codec);
        let mut format = codec
            .and_then(codec_label)
            .map(str::to_string)
            .or_else(|| self.suffix.clone());
        if self.is_cue
            && let Some(format) = format.as_mut()
        {
            format.push_str(" (CUE)");
        }
        let dsd_rate = probe.and_then(|p| p.dsd_rate);
        let sample_rate = match dsd_rate {
            Some(dsd) => Some(format!("DSD{}", dsd / 44_100)),
            None => probe.and_then(|p| p.sample_rate).map(fmt_sample_rate),
        };
        let bit_depth = probe
            .filter(|_| dsd_rate.is_none() && codec.is_some_and(is_lossless))
            .and_then(|p| p.bit_depth)
            .map(|bits| format!("{bits}-bit"));
        let bitrate = self
            .bitrate
            .filter(|_| dsd_rate.is_none())
            .map(|kbps| format!("{kbps} kbps"));
        let size = probe
            .and_then(|p| p.size)
            .or(self.remote_size)
            .map(|bytes| tr().size(bytes));
        [
            (s.duration.clone(), Some(self.duration.to_string())),
            (s.format.clone(), format),
            (s.sample_rate.clone(), sample_rate),
            (s.bit_depth.clone(), bit_depth),
            (s.bitrate.clone(), bitrate),
            (s.file_size.clone(), size),
            (s.source.clone(), Some(self.source.to_string())),
        ]
        .into_iter()
        .filter_map(|(label, value)| {
            value
                .filter(|value| !value.is_empty())
                .map(|value| (label, value.into()))
        })
        .chain(self.location.clone().map(|path| (s.location.clone(), path)))
        .collect()
    }
}

impl Render for TrackDetails {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = Colors::muted(cx);
        let muted_fg = Colors::muted_foreground(cx);
        let foreground = Colors::foreground(cx);
        let border = Colors::border(cx);
        let row = |(label, value): (SharedString, SharedString)| {
            h_flex()
                .items_start()
                .gap_3()
                .py_1()
                .child(
                    div()
                        .flex_shrink_0()
                        .w(rems(LABEL_WIDTH))
                        .text_color(muted_fg)
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_color(foreground)
                        .child(value),
                )
        };
        let section = |rows: Vec<(SharedString, SharedString)>| {
            v_flex().text_sm().children(rows.into_iter().map(row))
        };
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(cover_thumb(
                        self.cover.as_ref(),
                        COVER_SIZE,
                        4.,
                        muted,
                        muted_fg,
                    ))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap_0p5()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(foreground)
                                    .child(self.title.clone()),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(muted_fg)
                                    .child(self.artists.clone()),
                            ),
                    ),
            )
            .child(div().h(px(1.)).bg(border))
            .when(!self.tags.is_empty(), |el| {
                el.child(section(self.tags.clone()))
            })
            .child(section(self.file_rows()))
    }
}

fn server_title(sources: &[music_library::SourceSummary], source_id: i64) -> Option<SharedString> {
    let source = sources.iter().find(|source| source.id == source_id)?;
    let title = ServerKind::parse(&source.kind)
        .map(|kind| kind.title().to_string())
        .unwrap_or_else(|| source.kind.clone());
    Some(title.into())
}

/// Display name of a codec the decoder told apart; `None` for `Other` (the suffix stands).
fn codec_label(codec: Codec) -> Option<&'static str> {
    Some(match codec {
        Codec::Mp3 => "MP3",
        Codec::Aac => "AAC",
        Codec::Alac => "ALAC",
        Codec::Flac => "FLAC",
        Codec::Vorbis => "Ogg Vorbis",
        Codec::Opus => "Opus",
        Codec::Pcm => "PCM",
        Codec::Ape => "APE",
        Codec::Dsd => "DSD",
        Codec::Other => return None,
    })
}

/// Bit depth is a property of lossless audio only; a lossy decoder reports the depth it
/// decodes to, which says nothing about the file.
fn is_lossless(codec: Codec) -> bool {
    matches!(
        codec,
        Codec::Alac | Codec::Flac | Codec::Pcm | Codec::Ape | Codec::Dsd
    )
}

/// `44.1 kHz`, `48 kHz`, `88.2 kHz`, `352.8 kHz`.
fn fmt_sample_rate(rate: u32) -> String {
    let khz = rate / 1000;
    let rest = rate % 1000;
    if rest == 0 {
        return format!("{khz} kHz");
    }
    let fraction = format!("{rest:03}");
    format!("{khz}.{} kHz", fraction.trim_end_matches('0'))
}

#[cfg(test)]
mod tests {
    use super::{Codec, codec_label, fmt_sample_rate, is_lossless};

    #[test]
    fn sample_rates_read_as_khz() {
        assert_eq!(fmt_sample_rate(44_100), "44.1 kHz");
        assert_eq!(fmt_sample_rate(48_000), "48 kHz");
        assert_eq!(fmt_sample_rate(88_200), "88.2 kHz");
        assert_eq!(fmt_sample_rate(352_800), "352.8 kHz");
        assert_eq!(fmt_sample_rate(11_025), "11.025 kHz");
    }

    #[test]
    fn bit_depth_only_for_lossless() {
        assert!(is_lossless(Codec::Flac));
        assert!(is_lossless(Codec::Alac));
        assert!(!is_lossless(Codec::Mp3));
        assert!(!is_lossless(Codec::Opus));
        assert!(!is_lossless(Codec::Other));
    }

    #[test]
    fn unknown_codec_keeps_the_suffix() {
        assert_eq!(codec_label(Codec::Other), None);
        assert_eq!(codec_label(Codec::Flac), Some("FLAC"));
    }
}
