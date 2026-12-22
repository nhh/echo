//! "Dein Profil" (echo-375): Bild, Farbe und Text, wie andere sie auf
//! diesem Server sehen, mit Vorschau. Gespeichert wird erst mit
//! "Uebernehmen"; geht das schief, bleibt der Dialog offen und nennt den
//! Grund.

use echo_core::AvatarChange;
use echo_protocol::Wire;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    div, prelude::FluentBuilder as _, px, rgb,
};
use rust_i18n::t;

use super::ClientView;
use super::layout;
use super::picture_choice::{self, PictureChoice};
use super::profile_card::{self, CARD_W, Picture};
use super::typography::Typography as _;
use crate::accent;
use crate::profile_card::CardInfo;

const DIALOG_W: f32 = 680.0;
const PICTURE: f32 = 64.0;
const SWATCH: f32 = 24.0;
const SWATCH_RING: f32 = 2.0;
/// Die Schnellauswahl des Akzents ohne ihre beiden hellen Toene: auf denen
/// waere das Banner heller als die Schrift.
const COLORS: usize = 9;
const BIO_ROWS: (usize, usize) = (3, 6);
const COLUMN_GAP: f32 = 32.0;
const FIELD_GAP: f32 = 20.0;

/// Der Entwurf, bis er uebernommen oder verworfen ist.
struct ProfileForm {
    view: Entity<ClientView>,
    key: String,
    picture: Entity<PictureChoice>,
    color: Option<[u8; 3]>,
    bio: Entity<TextareaState>,
    /// Der Stand vom Server steht im Formular; vorher waere Speichern ein
    /// Loeschen.
    filled: bool,
    saving: bool,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl ProfileForm {
    fn new(
        view: Entity<ClientView>,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let bio = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(BIO_ROWS.0, BIO_ROWS.1)
                .soft_wrap(true)
        });
        let typed = cx.subscribe(&bio, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let min_loading = view.read(cx).client().settings().min_loading();
        let picture = cx.new(|_| PictureChoice::new(min_loading));
        let chosen = cx.observe(&picture, |this, _, cx| {
            this.error = None;
            cx.notify();
        });
        let changed = cx.observe_in(&view, window, |this, _, window, cx| this.sync(window, cx));
        let mut form = Self {
            view,
            key,
            picture,
            color: None,
            bio,
            filled: false,
            saving: false,
            error: None,
            _subscriptions: vec![typed, chosen, changed],
        };
        form.fill(window, cx);
        form
    }

    /// Uebernimmt den Stand vom Server, einmal.
    fn fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let client = self.view.read(cx).client();
        let Some(profile) = client.profiles().profile(&self.key) else {
            return;
        };
        self.color = profile.color;
        let bio = profile.bio.clone();
        self.bio.update(cx, |s, cx| s.set_value(bio, window, cx));
        self.filled = true;
    }

    /// Der Client meldet etwas: das Profil kam an oder ist gespeichert.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.filled {
            self.fill(window, cx);
        }
        if self.saving
            && let Some(result) = self
                .view
                .update(cx, |v, _| v.client_mut().take_profile_saved())
        {
            self.saving = false;
            match result {
                Ok(()) => window.close_dialog(cx),
                Err(error) => self.error = Some(error),
            }
        }
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.saving = true;
        self.error = None;
        let (color, bio, avatar) = (
            self.color,
            self.bio_text(cx),
            self.picture.read(cx).change().clone(),
        );
        self.view.update(cx, |v, cx| {
            v.client_mut().save_profile(color, bio, avatar);
            v.after_change(window, cx);
        });
        cx.notify();
    }

    fn bio_text(&self, cx: &App) -> String {
        self.bio.read(cx).value().trim().to_owned()
    }

    fn shown<'a>(&self, cx: &'a App) -> Picture<'a> {
        match self.picture.read(cx).change() {
            AvatarChange::Keep => Picture::Current,
            AvatarChange::Remove => Picture::Missing,
            AvatarChange::Set { path, .. } => Picture::File(path),
        }
    }

    /// Die Karte, wie andere sie nach dem Uebernehmen sehen.
    fn draft_card(&self, cx: &App) -> CardInfo {
        let client = self.view.read(cx).client();
        CardInfo {
            color: self.color,
            bio: self.bio_text(cx),
            ..client.card_info(&self.key, "")
        }
    }

    fn picture_field(&self, name: &str, cx: &App) -> Div {
        let size = px(PICTURE);
        let picture = profile_card::picture((&self.key, name), self.shown(cx), size, cx);
        let client = self.view.read(cx).client();
        let current = client.profiles().avatar(&self.key).is_some();
        field(t!("ui_profile.picture")).child(picture_choice::row(
            &self.picture,
            picture.into_any_element(),
            size,
            current,
            cx,
        ))
    }

    fn color_field(&self, cx: &mut Context<Self>) -> Div {
        let mut row = h_flex().flex_wrap().gap_2();
        for (index, accent) in accent::QUICK.iter().take(COLORS).enumerate() {
            let color = accent.0;
            let selected = self.color == Some(color);
            let [r, g, b] = color;
            row = row.child(
                div()
                    .id(("profile-color", index))
                    .size(px(SWATCH))
                    .rounded_md()
                    .cursor_pointer()
                    .border(px(SWATCH_RING))
                    .border_color(if selected {
                        cx.theme().foreground
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .bg(rgb(u32::from_be_bytes([0, r, g, b])))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.color = Some(color);
                        cx.notify();
                    })),
            );
        }
        field(t!("ui_profile.color")).child(row)
    }

    fn bio_field(&self, length: usize, cx: &Context<Self>) -> Div {
        let counter = div()
            .meta(cx)
            .when(length > Wire::MAX_BIO_CHARS, |d| {
                d.text_color(cx.theme().danger)
            })
            .child(format!("{length} / {}", Wire::MAX_BIO_CHARS));
        v_flex()
            .w_full()
            .gap_2()
            .child(
                h_flex()
                    .justify_between()
                    .child(div().strong().child(t!("ui_profile.about")))
                    .child(counter),
            )
            .child(Textarea::new(&self.bio))
    }

    /// Kreisel, solange das Profil laedt, oder dass es nicht ging.
    fn waiting(&self, cx: &App) -> AnyElement {
        let client = self.view.read(cx).client();
        if client.profiles().is_loading(&self.key) {
            layout::loading_state()
        } else {
            div()
                .py_6()
                .note(cx)
                .child(t!("ui_profile.load_failed"))
                .into_any_element()
        }
    }

    fn footer(&self, length: usize, cx: &mut Context<Self>) -> Div {
        let choice = self.picture.read(cx);
        let ready =
            self.filled && !choice.is_preparing() && !self.saving && length <= Wire::MAX_BIO_CHARS;
        let error = self.error.as_ref().or(choice.error()).cloned();
        layout::dialog_footer(cx)
            .items_center()
            .children(error.map(|error| {
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error)
            }))
            .child(
                Button::new("profile-cancel")
                    .label(t!("ui_profile.cancel"))
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .child(
                Button::new("profile-save")
                    .primary()
                    .label(t!("ui_profile.apply"))
                    .loading(self.saving)
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
    }
}

fn field(label: impl IntoElement) -> Div {
    v_flex().w_full().gap_2().child(div().strong().child(label))
}

impl Render for ProfileForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = crate::dock::is_narrow(f32::from(window.viewport_size().width));
        let length = self.bio_text(cx).chars().count();
        let body = if self.filled {
            let card = self.draft_card(cx);
            let fields = v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(FIELD_GAP))
                .child(self.picture_field(&card.name, cx))
                .child(self.color_field(cx))
                .child(self.bio_field(length, cx));
            let preview = v_flex()
                .flex_none()
                .gap_2()
                .when(narrow, gpui_kit::Styled::w_full)
                .when(!narrow, |d| d.w(px(CARD_W)))
                .child(div().meta(cx).child(t!("ui_profile.preview")))
                .child(profile_card::preview(&card, self.shown(cx), cx));
            div()
                .flex()
                .when(narrow, |d| d.flex_col().gap(px(FIELD_GAP)))
                .when(!narrow, |d| d.items_start().gap(px(COLUMN_GAP)))
                .child(fields)
                .child(preview)
                .into_any_element()
        } else {
            self.waiting(cx)
        };
        let server = self.view.read(cx).client().snapshot().server_name.clone();
        v_flex()
            .gap_4()
            .child(
                div()
                    .meta(cx)
                    .child(t!("ui_profile.only_here", server = server)),
            )
            .child(layout::dialog_scroll("profile-form", window).child(body))
            .child(self.footer(length, cx))
    }
}

/// Oeffnet das eigene Profil; ohne Verbindung gibt es keins.
pub(super) fn open(view: &Entity<ClientView>, window: &mut Window, cx: &mut App) {
    let Some(key) = view.update(cx, |v, cx| {
        let key = v.client().snapshot().me()?.fingerprint.clone();
        v.client_mut().open_profile(&key);
        // Das Ergebnis eines frueheren, abgebrochenen Dialogs.
        let _ = v.client_mut().take_profile_saved();
        v.pump(window, cx);
        Some(key)
    }) else {
        return;
    };
    let form = cx.new(|cx| ProfileForm::new(view.clone(), key, window, cx));
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .title(t!("ui_profile.title"))
            .w(super::dialog_w(DIALOG_W, window))
            .child(form.clone())
    });
}
