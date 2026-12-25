use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use artist_info::{ArtistFacts, Lookup};
use gpui::{
    App, AppContext, Context, Div, Entity, FontWeight, Hsla, ParentElement, RenderImage,
    SharedString, Styled, Subscription, div, px,
};
use gpui_component::{h_flex, v_flex};
use online::artists::{self, Indexed};
use ui_components::cover_thumb::artist_tile;
use ui_resources::i18n::{ArtistCardStrings, active, artist_card_strings_for};

use crate::artist_photos::PhotoTiles;
use crate::cover_art_cache::{drop_atlas_tile, render_tile};
use crate::library_service::{LibraryEvent, LibraryService};
use crate::localization::{LangChanged, LangEventBus};
use crate::services::LibraryEventsBus;
use crate::settings_store::SettingsStore;

const PHOTO_PX: u32 = 300;
const THUMB_PX: u32 = 80;
const PHOTO_SIZE: f32 = 150.;
const PHOTO_RADIUS: f32 = 6.;
const TOP_PAD: f32 = 12.;
pub const HEADER_HEIGHT: f32 = 182.;

pub struct Card {
    pub photo: Option<Arc<RenderImage>>,
    pub lines: Vec<SharedString>,
}

enum Slot {
    Loading,
    Missing,
    Ready {
        facts: Box<ArtistFacts>,
        card: Option<Rc<Card>>,
    },
}

fn slot_photo(slot: &Slot) -> Option<Arc<RenderImage>> {
    match slot {
        Slot::Ready {
            card: Some(card), ..
        } => card.photo.clone(),
        _ => None,
    }
}

pub struct ArtistCards {
    library: Arc<LibraryService>,
    cards: HashMap<String, Slot>,
    thumbs: PhotoTiles,
    photos: PhotoTiles,
    lookup: Lookup,
    online: bool,
    indexing: bool,
    index_again: bool,
    _library_subscription: Subscription,
    _lang_subscription: Subscription,
    _settings_observer: Subscription,
}

impl ArtistCards {
    pub fn create(
        library: Arc<LibraryService>,
        library_bus: &Entity<LibraryEventsBus>,
        lang_bus: &Entity<LangEventBus>,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            let library_subscription = cx.subscribe(
                library_bus,
                |this: &mut Self, _, event: &LibraryEvent, cx| {
                    if matches!(event, LibraryEvent::ScanIdle | LibraryEvent::CatalogChanged) {
                        this.index(cx);
                    }
                },
            );
            let lang_subscription = cx
                .subscribe(lang_bus, |this: &mut Self, _, _: &LangChanged, cx| {
                    this.relabel(cx)
                });
            let settings_observer =
                cx.observe_global::<SettingsStore>(|this: &mut Self, cx| this.follow_settings(cx));
            cx.spawn(async move |this, cx| {
                this.update(cx, |this: &mut Self, cx| this.index(cx)).ok()
            })
            .detach();
            Self {
                library,
                cards: HashMap::new(),
                thumbs: PhotoTiles::new(THUMB_PX),
                photos: PhotoTiles::new(PHOTO_PX),
                lookup: Lookup::new(),
                online: cx.global::<SettingsStore>().artist_info_from_internet(),
                indexing: false,
                index_again: false,
                _library_subscription: library_subscription,
                _lang_subscription: lang_subscription,
                _settings_observer: settings_observer,
            }
        })
    }

    pub fn card(&self, name: &str) -> Option<Rc<Card>> {
        if !self.online {
            return None;
        }
        match self.cards.get(name)? {
            Slot::Ready { card, .. } => card.clone(),
            Slot::Loading | Slot::Missing => None,
        }
    }

    pub fn thumb(&self, name: &str) -> Option<Arc<RenderImage>> {
        if !self.online {
            return None;
        }
        self.thumbs.get(name)
    }

    pub fn photo(&self, name: &str) -> Option<Arc<RenderImage>> {
        if !self.online {
            return None;
        }
        self.photos.get(name)
    }

    pub fn ensure_thumbs<'a>(
        &mut self,
        visible: usize,
        names: impl Iterator<Item = &'a str>,
        cx: &mut Context<Self>,
    ) {
        self.ensure(visible, names, Self::thumbs_mut, cx);
    }

    pub fn ensure_photos<'a>(
        &mut self,
        visible: usize,
        names: impl Iterator<Item = &'a str>,
        cx: &mut Context<Self>,
    ) {
        self.ensure(visible, names, Self::photos_mut, cx);
    }

    fn thumbs_mut(&mut self) -> &mut PhotoTiles {
        &mut self.thumbs
    }

    fn photos_mut(&mut self) -> &mut PhotoTiles {
        &mut self.photos
    }

    fn ensure<'a>(
        &mut self,
        visible: usize,
        names: impl Iterator<Item = &'a str>,
        store: fn(&mut Self) -> &mut PhotoTiles,
        cx: &mut Context<Self>,
    ) {
        if !self.online {
            return;
        }
        let tiles = store(self);
        let wanted = tiles.wanted(visible, names, cx);
        if wanted.is_empty() {
            return;
        }
        let (side, generation) = (tiles.side(), tiles.generation());
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            for name in wanted {
                let photo = {
                    let library = library.clone();
                    let name = name.clone();
                    cx.background_spawn(async move { read_photo(&library, &name, side) })
                        .await
                };
                let current = this.update(cx, |this, cx| {
                    let tiles = store(this);
                    if tiles.generation() != generation {
                        return false;
                    }
                    if tiles.finish(name, photo, cx) {
                        cx.notify();
                    }
                    true
                });
                if !matches!(current, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn load(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.cards.contains_key(name) {
            return;
        }
        self.cards.insert(name.to_string(), Slot::Loading);
        self.fetch(name.to_string(), cx);
    }

    fn refresh(&mut self, name: String, cx: &mut Context<Self>) {
        let thumb_retry = self.thumbs.forget(&name);
        let photo_retry = self.photos.forget(&name);
        if thumb_retry || photo_retry {
            cx.notify();
        }
        if self.cards.contains_key(&name) {
            self.fetch(name, cx);
        }
    }

    fn fetch(&mut self, name: String, cx: &mut Context<Self>) {
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            let stored = {
                let name = name.clone();
                cx.background_spawn(async move { read_card(&library, &name) })
                    .await
            };
            this.update(cx, |this, cx| {
                if !this.cards.contains_key(&name) {
                    return;
                }
                let slot = match stored {
                    Some((facts, photo)) => Slot::Ready {
                        card: build_card(&facts, photo, strings()).map(Rc::new),
                        facts: Box::new(facts),
                    },
                    None => Slot::Missing,
                };
                let photo = slot_photo(&slot);
                if let Some(old) = this.cards.insert(name, slot).as_ref().and_then(slot_photo)
                    && !photo.as_ref().is_some_and(|new| Arc::ptr_eq(new, &old))
                {
                    drop_atlas_tile(old, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn relabel(&mut self, cx: &mut Context<Self>) {
        for slot in self.cards.values_mut() {
            if let Slot::Ready { facts, card } = slot {
                let photo = card.as_ref().and_then(|card| card.photo.clone());
                *card = build_card(facts, photo, strings()).map(Rc::new);
            }
        }
        cx.notify();
    }

    fn follow_settings(&mut self, cx: &mut Context<Self>) {
        let online = cx.global::<SettingsStore>().artist_info_from_internet();
        if online == self.online {
            return;
        }
        self.online = online;
        if online {
            self.index(cx);
        } else {
            self.thumbs.clear(cx);
            self.photos.clear(cx);
        }
        cx.notify();
    }

    fn index(&mut self, cx: &mut Context<Self>) {
        if !self.online || self.library.is_scanning() {
            return;
        }
        if self.indexing {
            self.index_again = true;
            return;
        }
        self.indexing = true;
        let library = self.library.clone();
        let lookup = self.lookup.clone();
        cx.spawn(async move |this, cx| {
            let steps = {
                let library = library.clone();
                cx.background_spawn(async move { artists::pending(&*library.repo()) })
                    .await
            };
            if !steps.is_empty() {
                log::info!("artist info: {} steps to index", steps.len());
            }
            for step in steps {
                if !this.read_with(cx, |this, _| this.online).unwrap_or(false) {
                    break;
                }
                let library = library.clone();
                let lookup = lookup.clone();
                let indexed = net_runtime::unblock(move || {
                    artists::run(&lookup, &*library.repo(), &|| library.is_scanning(), step)
                })
                .await;
                match indexed {
                    Indexed::Saved(name) => {
                        if this.update(cx, |this, cx| this.refresh(name, cx)).is_err() {
                            return;
                        }
                    }
                    Indexed::Skipped => {}
                    Indexed::Offline | Indexed::Scanning => break,
                }
            }
            this.update(cx, |this, cx| {
                this.indexing = false;
                if std::mem::take(&mut this.index_again) {
                    this.index(cx);
                }
            })
            .ok();
        })
        .detach();
    }
}

fn strings() -> &'static ArtistCardStrings {
    artist_card_strings_for(active())
}

fn read_card(
    library: &LibraryService,
    name: &str,
) -> Option<(ArtistFacts, Option<Arc<RenderImage>>)> {
    let row = library.artist_info(name)?;
    let facts: ArtistFacts = serde_json::from_str(row.facts.as_deref()?).ok()?;
    let photo = row
        .photo
        .as_deref()
        .and_then(|bytes| decode_photo(bytes, PHOTO_PX));
    Some((facts, photo))
}

fn read_photo(library: &LibraryService, name: &str, side: u32) -> Option<Arc<RenderImage>> {
    let row = library.artist_info(name)?;
    decode_photo(row.photo.as_deref()?, side)
}

fn decode_photo(bytes: &[u8], side: u32) -> Option<Arc<RenderImage>> {
    let decoded = image::load_from_memory(bytes).ok()?;
    let raster = decoded
        .resize_to_fill(side, side, image::imageops::FilterType::Triangle)
        .to_rgba8();
    Some(render_tile(raster))
}

fn build_card(
    facts: &ArtistFacts,
    photo: Option<Arc<RenderImage>>,
    strings: &ArtistCardStrings,
) -> Option<Card> {
    let lines: Vec<SharedString> = artists::card_lines(facts, strings)
        .into_iter()
        .map(SharedString::from)
        .collect();
    if lines.is_empty() && photo.is_none() {
        return None;
    }
    Some(Card { photo, lines })
}

pub fn card_header(
    card: &Card,
    name: SharedString,
    controls: Div,
    muted_fg: Hsla,
    fallback_bg: Hsla,
) -> Div {
    h_flex()
        .w_full()
        .h(px(HEADER_HEIGHT))
        .pt(px(TOP_PAD))
        .pl_4()
        .pr_6()
        .gap_4()
        .items_start()
        .child(artist_tile(
            card.photo.as_ref(),
            PHOTO_SIZE,
            PHOTO_RADIUS,
            fallback_bg,
            muted_fg,
        ))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap_1()
                .pt_1()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(name),
                )
                .children(card.lines.iter().map(|text| {
                    div()
                        .text_sm()
                        .text_color(muted_fg)
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(text.clone())
                })),
        )
        .child(controls)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_to_show_is_no_card() {
        let strings = artist_card_strings_for(ui_resources::i18n::Lang::En);
        assert!(build_card(&ArtistFacts::default(), None, strings).is_none());
    }
}
