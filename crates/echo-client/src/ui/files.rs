//! Der Dateibereich des eigenen Kanals (wie `FilesPane.cs`): oben der Pfad,
//! darunter die Liste, unten die
//! laufende Uebertragung und der belegte Platz. Dateien aus dem System
//! werden durch Ablegen hochgeladen, Eintraege durch Ziehen auf einen
//! Ordner oder eine Stufe des Pfads verschoben.

use echo_core::text::{FileKind, file_tag, format_bytes, format_progress, format_rate};
use echo_protocol::FileEntryDto;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable, StyledExt, WindowExt as _,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, ExternalPaths, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use rust_i18n::t;
use time::OffsetDateTime;

use super::ClientView;
use super::layout;
use super::typography::Typography as _;
use crate::files::{Direction, TransferState, join, uploaded_label};

const TABLE_HEADER_H: f32 = 34.0;
const ROW_H: f32 = 44.0;
/// Innenrand einer Zeile, damit die Auswahlflaeche ueber den Text hinausgeht.
const ROW_PAD: f32 = 8.0;
const TILE: f32 = 28.0;
const TILE_TAG_SIZE: f32 = 9.0;
const SIZE_COL: f32 = 88.0;
const BY_COL: f32 = 140.0;
const WHEN_COL: f32 = 120.0;
const DIALOG_W: f32 = 420.0;
/// Die alte Liste unter dem Spinner einer eigenen Aktion: noch lesbar,
/// aber erkennbar nicht aktuell.
const BUSY_OPACITY: f32 = 0.4;
const QUOTA_W: f32 = 180.0;

/// Gezogene Eintraege des Dateibereichs.
#[derive(Clone)]
pub(super) struct DraggedFiles {
    pub(super) ids: Vec<String>,
    label: SharedString,
}

impl Render for DraggedFiles {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::drag::drag_chip(IconName::File, self.label.clone(), cx)
    }
}

/// Der ganze Bereich.
pub(super) fn render(view: &ClientView, narrow: bool, cx: &mut Context<ClientView>) -> AnyElement {
    let files = view.client.files();
    let body = if files.channel() == 0 {
        note(&t!("ui_files.no_channel"), cx)
    } else if let Some(error) = files.error() {
        div()
            .p_6()
            .text_color(cx.theme().danger)
            .child(error.to_owned())
            .into_any_element()
    } else if files.entries().is_empty() && files.is_loading() {
        loading()
    } else if files.entries().is_empty() {
        empty(cx)
    } else if files.is_acting() {
        busy(table(view, narrow, cx))
    } else {
        table(view, narrow, cx)
    };
    v_flex()
        .id("files")
        .flex_1()
        .min_h_0()
        .drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().primary.opacity(0.08)))
        .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
            this.client.upload(paths.paths().to_vec());
            this.after_change(window, cx);
        }))
        .children(breadcrumb(view, narrow, cx))
        .child(div().flex_1().min_h_0().child(body))
        .child(footer(view, narrow, cx))
        .into_any_element()
}

fn note(text: &str, cx: &Context<ClientView>) -> AnyElement {
    v_flex()
        .size_full()
        .p_6()
        .items_center()
        .justify_center()
        .text_color(cx.theme().muted_foreground)
        .child(text.to_owned())
        .into_any_element()
}

/// Die Liste waehrend einer eigenen Aktion: abgeblendet, der Spinner
/// darueber faengt die Klicks ab, bis die neue Liste da ist.
fn busy(table: AnyElement) -> AnyElement {
    div()
        .relative()
        .size_full()
        .child(div().size_full().opacity(BUSY_OPACITY).child(table))
        .child(
            div()
                .id("files-busy")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .child(Spinner::new()),
        )
        .into_any_element()
}

/// Der Spinner, zentriert wie der leere Zustand.
fn loading() -> AnyElement {
    v_flex()
        .size_full()
        .p_6()
        .items_center()
        .justify_center()
        .child(Spinner::new())
        .into_any_element()
}

fn empty(cx: &mut Context<ClientView>) -> AnyElement {
    v_flex()
        .size_full()
        .p_6()
        .gap_1()
        .items_center()
        .justify_center()
        .text_color(cx.theme().muted_foreground)
        .child(layout::empty_badge(IconName::FolderOpen, cx))
        .child(
            div()
                .text_color(cx.theme().foreground)
                .font_semibold()
                .child(t!("ui_files.empty")),
        )
        .child(
            h_flex().gap_1().child(t!("ui_files.empty_drop")).child(
                h_flex()
                    .child(
                        Button::new("files-empty-upload")
                            .link()
                            .label(t!("ui_files.empty_upload"))
                            .on_click(cx.listener(|_, _, _, cx| pick_uploads(cx))),
                    )
                    .child("."),
            ),
        )
        .into_any_element()
}

/// Der Pfad erst im Unterordner: in der Wurzel stuende nur der Kanalname,
/// den der Kanalkopf schon zeigt (echo-298).
fn breadcrumb(view: &ClientView, narrow: bool, cx: &mut Context<ClientView>) -> Option<AnyElement> {
    let files = view.client.files();
    let crumbs = files.breadcrumb();
    if crumbs.len() < 2 {
        return None;
    }
    let last = crumbs.len() - 1;
    let mut path = h_flex().flex_1().min_w_0().gap_1().overflow_hidden();
    for (i, crumb) in crumbs.into_iter().enumerate() {
        if i > 0 {
            path = path.child(
                Icon::new(IconName::ChevronRight)
                    .xsmall()
                    .text_color(cx.theme().muted_foreground),
            );
        }
        let target = crumb.path.clone();
        let into = crumb.path.clone();
        let step = div()
            .id(("crumb", i))
            .px_1()
            .rounded_sm()
            .truncate()
            .when(i == last, StyledExt::font_semibold)
            .when(i < last, |s| {
                s.cursor_pointer()
                    .text_color(cx.theme().muted_foreground)
                    .hover(|s| s.text_color(cx.theme().foreground))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.client.enter_folder(&target);
                        this.after_change(window, cx);
                    }))
            })
            .drag_over::<DraggedFiles>(|s, _, _, cx| s.bg(cx.theme().primary.opacity(0.15)))
            .on_drop(
                cx.listener(move |this, dragged: &DraggedFiles, window, cx| {
                    this.client.move_files(&dragged.ids, &into);
                    this.after_change(window, cx);
                }),
            )
            .child(crumb.label);
        path = path.child(step);
    }
    h_flex()
        .px(super::app_inset(narrow))
        .py_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .text_sm()
        .child(path)
        .into_any_element()
        .into()
}

/// "Neuer Ordner" und "Hochladen …" fuer die Aktionsleiste im Kanalkopf;
/// schmal nur als Symbole.
pub(super) fn header_actions(
    view: &ClientView,
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let online = view.client.connected();
    let upload = Button::new("files-upload")
        .primary()
        .when(narrow, Sizable::small)
        .icon(IconName::Upload)
        .disabled(!online)
        .on_click(cx.listener(|_, _, _, cx| pick_uploads(cx)));
    let upload = if narrow {
        upload.tooltip(t!("ui_files.upload"))
    } else {
        upload.label(t!("ui_files.upload"))
    };
    h_flex()
        .gap_2()
        .child(
            Button::new("files-folder")
                .ghost()
                .when(narrow, Sizable::small)
                .icon(IconName::FolderPlus)
                .tooltip(t!("ui_files.new_folder"))
                .disabled(!online)
                .on_click(cx.listener(|_, _, window, cx| {
                    let view = cx.entity();
                    ask_name(view, NameAsk::NewFolder, window, cx);
                })),
        )
        .child(upload)
        .into_any_element()
}

fn pick_uploads(cx: &mut Context<ClientView>) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: Some(t!("ui_files.upload_prompt").into()),
    });
    cx.spawn(async move |this, cx| {
        if let Ok(Ok(Some(paths))) = picked.await {
            let _ = this.update(cx, |this, cx| {
                this.client.upload(paths);
                cx.notify();
            });
        }
    })
    .detach();
}

fn table(view: &ClientView, narrow: bool, cx: &mut Context<ClientView>) -> AnyElement {
    let files = view.client.files();
    let offset = view.client.offset();
    let now = OffsetDateTime::now_utc();
    let mut list = v_flex()
        .id("file-list")
        .size_full()
        .overflow_y_scroll()
        .gap_0p5()
        .pb_2()
        // Die Zeilen haben selbst `ROW_PAD` fuer die Auswahlflaeche; der Text
        // steht so buendig mit Kopfzeile und Fusszeile.
        .px(super::app_inset(narrow) - px(ROW_PAD));
    if !narrow {
        list = list.child(
            h_flex()
                .h(px(TABLE_HEADER_H))
                .px(px(ROW_PAD))
                .mb_1()
                .gap_4()
                .border_b_1()
                .border_color(cx.theme().border)
                .section(cx)
                .child(div().w(px(TILE)))
                .child(div().flex_1().child(t!("ui_files.col_name")))
                .child(
                    div()
                        .w(px(SIZE_COL))
                        .text_right()
                        .child(t!("ui_files.col_size")),
                )
                .child(div().w(px(BY_COL)).child(t!("ui_files.col_by")))
                .child(div().w(px(WHEN_COL)).child(t!("ui_files.col_when"))),
        );
    }
    let selection = files.selection();
    for (index, entry) in files.entries().iter().enumerate() {
        let when = uploaded_label(entry.uploaded_at, offset, now);
        let selected = files.is_selected(&entry.id);
        list = list.child(row(index, entry, &when, selected, &selection, narrow, cx));
    }
    list.into_any_element()
}

/// Was beim Ziehen an der Maus haengt: die Auswahl, wenn die Zeile
/// dazugehoert, sonst nur sie.
fn dragged_files(entry: &FileEntryDto, selected: bool, selection: &[FileEntryDto]) -> DraggedFiles {
    let dragged: Vec<FileEntryDto> = if selected {
        selection.to_vec()
    } else {
        vec![entry.clone()]
    };
    DraggedFiles {
        ids: dragged.iter().map(|e| e.id.clone()).collect(),
        label: if dragged.len() == 1 {
            t!("ui_files.move_one")
        } else {
            t!("ui_files.move_many", n = dragged.len())
        }
        .into(),
    }
}

#[allow(clippy::too_many_arguments)] // Eine Zeile braucht ihren ganzen Zusammenhang.
fn row(
    index: usize,
    entry: &FileEntryDto,
    when: &str,
    selected: bool,
    selection: &[FileEntryDto],
    narrow: bool,
    cx: &mut Context<ClientView>,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let size = if entry.is_folder {
        String::new()
    } else {
        format_bytes(entry.size)
    };
    let name = v_flex()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .truncate()
                .when(entry.is_folder, StyledExt::font_semibold)
                .child(entry.name.clone()),
        )
        .when(narrow, |col| {
            col.child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .truncate()
                    .child(format!("{when} · {}", entry.uploaded_by_name)),
            )
        });
    let drag = dragged_files(entry, selected, selection);
    let opened = entry.clone();
    let line = h_flex()
        .id(("file", index))
        .h(px(ROW_H))
        .px(px(ROW_PAD))
        .gap_4()
        .rounded_md()
        .when(selected, |s| s.bg(cx.theme().list_active))
        .hover(|s| s.bg(cx.theme().list_hover))
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            if event.click_count() >= 2 {
                this.client.open_file(&opened);
            } else {
                let keys = event.modifiers();
                this.client
                    .click_file(index, keys.control || keys.platform, keys.shift);
            }
            this.after_change(window, cx);
        }))
        .on_mouse_down(
            gpui_kit::MouseButton::Right,
            cx.listener(move |this, _, _, cx| {
                this.client.select_file_for_menu(index);
                cx.notify();
            }),
        )
        .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
        .child(tile(entry, cx))
        .child(name)
        .child(
            div()
                .w(px(SIZE_COL))
                .text_right()
                .text_color(muted)
                .child(size),
        )
        .when(!narrow, |r| {
            r.child(
                div()
                    .w(px(BY_COL))
                    .truncate()
                    .text_color(muted)
                    .child(entry.uploaded_by_name.clone()),
            )
            .child(
                div()
                    .w(px(WHEN_COL))
                    .text_color(muted)
                    .child(when.to_owned()),
            )
        });
    let line = if entry.is_folder {
        let into = entry.name.clone();
        line.drag_over::<DraggedFiles>(|s, _, _, cx| s.border_1().border_color(cx.theme().primary))
            .on_drop(
                cx.listener(move |this, dragged: &DraggedFiles, window, cx| {
                    let folder = join(this.client.files().folder(), &into);
                    this.client.move_files(&dragged.ids, &folder);
                    this.after_change(window, cx);
                }),
            )
    } else {
        line
    };
    let owner = cx.entity();
    line.context_menu(move |menu, _, cx| file_menu(menu, &owner, cx))
        .into_any_element()
}

/// Die farbige Kachel mit Ordner-Symbol oder Dateiendung.
fn tile(entry: &FileEntryDto, cx: &Context<ClientView>) -> AnyElement {
    let kind = FileKind::of(&entry.name, entry.is_folder);
    let color = kind_color(kind, cx);
    let inner = if entry.is_folder {
        Icon::new(IconName::Folder)
            .small()
            .text_color(color)
            .into_any_element()
    } else {
        div()
            .text_size(px(TILE_TAG_SIZE))
            .font_semibold()
            .text_color(color)
            .child(file_tag(&entry.name))
            .into_any_element()
    };
    div()
        .size(px(TILE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .bg(color.opacity(0.15))
        .child(inner)
        .into_any_element()
}

fn kind_color(kind: FileKind, cx: &Context<ClientView>) -> Hsla {
    let theme = cx.theme();
    match kind {
        FileKind::Folder => theme.yellow,
        FileKind::Pdf => theme.red,
        FileKind::Image => theme.green,
        FileKind::Video => theme.blue,
        FileKind::Audio => theme.warning,
        FileKind::Other => theme.muted_foreground,
    }
}

/// Das Menue fuer die Auswahl: fuer einen Eintrag alles, fuer mehrere
/// Laden und Loeschen.
fn file_menu(menu: PopupMenu, owner: &Entity<ClientView>, cx: &App) -> PopupMenu {
    let selection = owner.read(cx).client.files().selection();
    let ids: Vec<String> = selection.iter().map(|e| e.id.clone()).collect();
    let mut menu = menu;
    if let [entry] = selection.as_slice() {
        if !entry.is_folder && FileKind::of(&entry.name, false) == FileKind::Image {
            let shown = entry.clone();
            menu = menu.item(act(&t!("ui_files.show"), IconName::Eye, owner, move |c| {
                c.view_file(&shown);
            }));
        }
        if !entry.is_folder {
            let loaded = entry.clone();
            menu = menu.item(act(
                &t!("ui_files.download"),
                IconName::Download,
                owner,
                move |c| {
                    c.download(std::slice::from_ref(&loaded));
                },
            ));
        }
        let (id, name, view) = (entry.id.clone(), entry.name.clone(), owner.clone());
        menu = menu.item(
            PopupMenuItem::new(t!("ui_files.rename_menu"))
                .icon(IconName::Pencil)
                .on_click(move |_, window, cx| {
                    ask_name(
                        view.clone(),
                        NameAsk::Rename {
                            id: id.clone(),
                            name: name.clone(),
                        },
                        window,
                        cx,
                    );
                }),
        );
        return menu
            .separator()
            .item(delete_item(t!("ui_files.delete").into(), owner, &selection));
    }
    let files = selection.iter().filter(|e| !e.is_folder).count();
    let loaded = selection.clone();
    menu.item(
        act(
            &if files == 1 {
                t!("ui_files.download_one")
            } else {
                t!("ui_files.download_many", n = files)
            },
            IconName::Download,
            owner,
            move |c| c.download(&loaded),
        )
        .disabled(files == 0),
    )
    .separator()
    .item(delete_item(
        if ids.len() == 1 {
            t!("ui_files.delete_one")
        } else {
            t!("ui_files.delete_many", n = ids.len())
        }
        .into(),
        owner,
        &selection,
    ))
}

/// Loeschen fragt erst nach; geloeschte Dateien kommen nicht zurueck.
fn delete_item(
    label: SharedString,
    owner: &Entity<ClientView>,
    selection: &[FileEntryDto],
) -> PopupMenuItem {
    let (owner, selection) = (owner.clone(), selection.to_vec());
    PopupMenuItem::new(label)
        .icon(IconName::Trash)
        .on_click(move |_, window, cx| {
            confirm_delete(owner.clone(), &selection, window, cx);
        })
}

fn confirm_delete(
    view: Entity<ClientView>,
    entries: &[FileEntryDto],
    window: &mut Window,
    cx: &mut App,
) {
    let title = if let [entry] = entries {
        t!("ui_files.confirm_delete_one", name = entry.name)
    } else {
        t!("ui_files.confirm_delete_many", n = entries.len())
    };
    let body = if entries.iter().any(|e| e.is_folder) {
        t!("ui_files.confirm_delete_folders")
    } else {
        t!("ui_files.confirm_delete_files")
    };
    let ids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
    window.open_dialog(cx, move |dialog, window, cx| {
        let (view, ids) = (view.clone(), ids.clone());
        dialog
            .title(title.clone())
            .w(super::dialog_w(DIALOG_W, window))
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(body.clone()),
            )
            .footer(
                layout::dialog_footer(cx)
                    .child(
                        Button::new("files-delete-cancel")
                            .label(t!("ui_files.cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("files-delete-confirm")
                            .danger()
                            .label(t!("ui_files.delete"))
                            .on_click(move |_, window, cx| {
                                view.update(cx, |v, cx| {
                                    v.client.delete_files(&ids);
                                    v.after_change(window, cx);
                                });
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

fn act(
    label: &str,
    icon: IconName,
    owner: &Entity<ClientView>,
    run: impl Fn(&mut crate::client::Client) + 'static,
) -> PopupMenuItem {
    let owner = owner.clone();
    PopupMenuItem::new(label.to_owned())
        .icon(icon)
        .on_click(move |_, window, cx| {
            owner.update(cx, |v, cx| {
                run(&mut v.client);
                v.after_change(window, cx);
            });
        })
}

/// Wofuer nach einem Namen gefragt wird.
enum NameAsk {
    NewFolder,
    Rename { id: String, name: String },
}

fn ask_name(view: Entity<ClientView>, ask: NameAsk, window: &mut Window, cx: &mut App) {
    let (title, label, confirm, value) = match &ask {
        NameAsk::NewFolder => (
            t!("ui_files.new_folder"),
            t!("ui_files.col_name"),
            t!("ui_files.create"),
            String::new(),
        ),
        NameAsk::Rename { name, .. } => (
            t!("ui_files.rename"),
            t!("ui_files.new_name"),
            t!("ui_files.rename"),
            name.clone(),
        ),
    };
    let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
    input.update(cx, |s, cx| s.focus(window, cx));
    let ask = std::rc::Rc::new(ask);
    window.open_dialog(cx, move |dialog, window, cx| {
        let (owner, text, ask) = (view.clone(), input.clone(), ask.clone());
        dialog
            .title(title.clone().into_owned())
            .w(super::dialog_w(DIALOG_W, window))
            .child(
                Form::new().child(
                    Field::new()
                        .label(label.clone().into_owned())
                        .child(Input::new(&input)),
                ),
            )
            .footer(
                layout::dialog_footer(cx)
                    .child(
                        Button::new("name-cancel")
                            .label(t!("ui_files.cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("name-confirm")
                            .primary()
                            .label(confirm.clone().into_owned())
                            .on_click(move |_, window, cx| {
                                let value = text.read(cx).value().to_string();
                                owner.update(cx, |v, cx| {
                                    match ask.as_ref() {
                                        NameAsk::NewFolder => v.client.create_folder(&value),
                                        NameAsk::Rename { id, .. } => {
                                            v.client.rename_file(id, &value);
                                        }
                                    }
                                    v.after_change(window, cx);
                                });
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

/// Unten: die erste Uebertragung, wartende, und der belegte Platz.
fn footer(view: &ClientView, narrow: bool, cx: &mut Context<ClientView>) -> AnyElement {
    let transfers = view.client.transfers();
    let quota = view.client.files().quota();
    let mut bar = h_flex()
        .h(px(layout::BAR_FOOTER_H))
        .flex_none()
        .px(super::app_inset(narrow))
        .gap_4()
        .border_t_1()
        .border_color(cx.theme().border)
        .text_xs()
        .text_color(cx.theme().muted_foreground);
    if let Some(t) = transfers.shown() {
        let waiting = t.state() == TransferState::Waiting;
        let icon = match (waiting, t.direction) {
            (true, _) => IconName::Clock,
            (false, Direction::Up) => IconName::ArrowUp,
            (false, Direction::Down) => IconName::ArrowDown,
        };
        let status = if waiting {
            t!("ui_files.waiting").into_owned()
        } else {
            format!("{} %", t.percent())
        };
        let detail = format!(
            "{} · {}",
            format_progress(t.progress.done(), t.progress.total()),
            format_rate(t.rate())
        );
        let id = t.id;
        #[allow(clippy::cast_precision_loss)] // 0 bis 100.
        let value = t.percent() as f32;
        bar = bar.child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .child(Icon::new(icon).small())
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .text_color(cx.theme().foreground)
                                        .child(t.name.clone()),
                                )
                                .child(status),
                        )
                        .child(Progress::new("transfer-progress").value(value))
                        .when(!waiting, |c| c.child(detail)),
                )
                .when(transfers.behind() > 0, |r| {
                    r.child(t!("ui_files.waiting_behind", n = transfers.behind()))
                })
                .child(
                    Button::new("transfer-cancel")
                        .ghost()
                        .xsmall()
                        .icon(IconName::X)
                        .tooltip(t!("ui_files.cancel"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.client.cancel_transfer(id);
                            cx.notify();
                        })),
                ),
        );
    } else if !narrow {
        bar = bar.child(div().flex_1());
    }
    if let Some((used, limit)) = quota {
        #[allow(clippy::cast_precision_loss)] // Fuer die Anzeige genau genug.
        let share = if limit == 0 {
            0.0
        } else {
            (used as f32 / limit as f32 * 100.0).min(100.0)
        };
        bar = bar.child(
            v_flex()
                .when(narrow, |c| c.flex_1().min_w_0())
                .when(!narrow, |c| c.w(px(QUOTA_W)))
                .gap_1()
                .child(div().truncate().child(t!(
                    "ui_files.quota",
                    used = format_bytes(used),
                    limit = format_bytes(limit)
                )))
                .child(Progress::new("quota").value(share)),
        );
    }
    bar.into_any_element()
}
