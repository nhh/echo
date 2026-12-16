# Changelog

All notable changes to **echo** are documented in this file.

## Unreleased — UI/UX Polish: Spacing, Borders & Button Sizes

A dedicated visual polish pass across the desktop client introducing shared layout tokens (`crates/echo-client/src/ui/layout.rs`) so headers, footers, cards, bubbles, borders, and button sizes follow a single, consistent visual rhythm in both dark and light themes as well as narrow docked windows.

### Summary of Changes

- **Aligned Window Chrome & App Rail**
  - Unified all bottom chrome bars (`self_bar`, chat input bar, and files footer) to a shared `64 px` height (`BAR_FOOTER_H`), matching the `64 px` header bars (`BAR_HEADER_H`) so horizontal dividers run seamlessly across the sidebar and main pane.
  - Refined the vertical app rail from `60 px` / `44 px` buttons to a crisper `52 px` rail with `36 px` buttons (`20 px` icons), vertically centering the first app button on the `64 px` header axis.
  - Tightened the narrow-window horizontal app bar to `44 px` height with `32 px` buttons (`18 px` icons) to reclaim vertical space.
  - Sized the sidebar action bar controls (`mic`, `speaker`, `screen share`, `away`, `settings`) and server menu trigger to standard `32 px` medium icon buttons, and sized the voice-level meter cleanly to `4 px`.
  - Fixed a stray right border on the sidebar when disconnected in narrow mode.

- **Server Tree & Own-Channel Rows**
  - Increased tree row height to `30 px` with `2 px` vertical rhythm and balanced horizontal inset so rows no longer sit flush against the window edge.
  - Moved the own-channel highlight onto the rounded row container (`rounded-md`) instead of a sharp-cornered inner box.
  - Centered spacer labels and horizontal divider spacers symmetrically inside the tree.

- **Chat, Emoji Picker & Screen Stage**
  - Expanded chat bubble padding to `12 × 8 px` with a `4 px` gap below the author header, and refined own-message tint and border opacity (`12%` fill / `28%` border) for balanced contrast in both light and dark modes.
  - Added a subtle warning border and roomier horizontal padding (`12 × 8 px`) to poke banners, subtle borders to gallery tiles, and matched the reaction trigger button height (`26 px`) and pill radius to adjacent reaction pills.
  - Added a bottom separator under the emoji picker's quick-react bar and spacing beneath its `Server` / `Standard` section headings.
  - Added a bottom divider to the screen-share stage, aligned its header bar with `app_inset`, upgraded its close button from `xsmall` to `small`, and gave wide-mode stream buttons medium `32 px` sizing.

- **Timeline, Posts & Thread Drawer**
  - Unified composer and post card padding to `16 × 14 px` so inputs and posts align on the same vertical edge.
  - Upgraded primary composer actions (`Post`, `Comment`), attach buttons, and the channel-tag selector to consistent `32 px` medium buttons, outlined the timeline filter button, and bumped the thread link button to `small`.
  - Added `rounded-md` corners and `1 px` borders to single GIFs and post/comment image tiles, unified comment bubbles to `rounded-lg` with `1 px` borders and `6 px` stack spacing, added hover feedback to post reaction pills, and added top borders separating the post, comment list, and composer in the thread drawer.

- **Files & Welcome View**
  - Upgraded wide-mode file header actions (`New Folder`, `Upload …`) to medium `32 px` buttons with `8 px` spacing while keeping compact `small` buttons in narrow mode.
  - Styled the file table header with the shared `section` typography role and a bottom border, increased column spacing to `16 px`, aligned row selection/hover states with `list_active` / `list_hover`, and removed the stray space before the period in the empty-folder upload prompt.
  - Increased the welcome screen primary connect CTA height to `40 px` to balance the `64 px` favorite cards above it.

- **Consistent Dialog Footers, Borders & Actions**
  - Introduced a shared `dialog_footer` helper with a `1 px` top border, `12 px` top padding, and right-aligned buttons across every dialog—fixing the full-width stretched `Done` button in the dock dialog.
  - Fixed monitor-map horizontal padding in the dock dialog and used `1 px` borders for unselected monitors vs. `2 px` for the selected monitor.
  - Wrapped SHA-256 host-key fingerprints in bordered monospace containers.
  - Added bottom borders under the `Audio` and `General` column headers in Settings and under the `Favorites` header in Connect, and standardized row delete icon buttons to `small` (`24 px`).
  - Styled destructive moderation confirmations (`Ban`, `Kick`) with the `danger` button variant.
  - Upgraded the Custom Emojis `Add …` button to medium `32 px` and placed the emoji rows inside a bordered container with padded, hoverable rows.

---

### Before / After Detail Comparisons

#### Top Chrome, App Rail & Action Bar
Refined `52 px` app rail with `36 px` buttons aligned on the `64 px` header axis, medium `32 px` sidebar action controls, and centered tree spacers.

| Before | After |
| :---: | :---: |
| ![Top chrome before](docs/changelog/ui-polish/chrome-top-before.png) | ![Top chrome after](docs/changelog/ui-polish/chrome-top-after.png) |

#### Bottom Bar Alignment & Voice Meter
Unified `64 px` bottom bar height aligns the sidebar `self_bar` and main-pane footer into a single continuous line, with a crisp `4 px` voice meter.

| Before | After |
| :---: | :---: |
| ![Bottom bar alignment before](docs/changelog/ui-polish/chrome-bottom-before.png) | ![Bottom bar alignment after](docs/changelog/ui-polish/chrome-bottom-after.png) |

#### Server Tree & Own-Channel Highlight
Rounded own-channel rows (`rounded-md`), `30 px` row height, and balanced tree padding.

| Before | After |
| :---: | :---: |
| ![Server tree before](docs/changelog/ui-polish/tree-own-channel-before.png) | ![Server tree after](docs/changelog/ui-polish/tree-own-channel-after.png) |

#### Chat Bubbles, Poke Banner & Reactions
Bordered poke banner, `12 × 8 px` chat bubble padding with `4 px` header spacing, and pill-shaped reaction trigger matching the `26 px` reaction pills.

| Before | After |
| :---: | :---: |
| ![Chat bubbles before](docs/changelog/ui-polish/chat-bubbles-before.png) | ![Chat bubbles after](docs/changelog/ui-polish/chat-bubbles-after.png) |

#### Timeline Cards, GIFs & Comment Bubbles
Aligned `16 × 14 px` composer and post card padding, medium `Post` button, outlined filter control, bordered channel tag, rounded & bordered GIFs, and bordered `rounded-lg` comment bubbles.

| Before | After |
| :---: | :---: |
| ![Timeline cards before](docs/changelog/ui-polish/timeline-cards-before.png) | ![Timeline cards after](docs/changelog/ui-polish/timeline-cards-after.png) |

#### File Storage Header & Table
Medium `32 px` header buttons, bold bordered column header row, wider `16 px` column separation, and consistent list selection styling.

| Before | After |
| :---: | :---: |
| ![Files header before](docs/changelog/ui-polish/files-header-before.png) | ![Files header after](docs/changelog/ui-polish/files-header-after.png) |

#### Narrow Window Chrome
Compact `44 px` horizontal app bar with `32 px` icons paired with medium `32 px` sidebar action buttons.

| Before | After |
| :---: | :---: |
| ![Narrow chrome before](docs/changelog/ui-polish/narrow-bar-before.png) | ![Narrow chrome after](docs/changelog/ui-polish/narrow-bar-after.png) |

#### Screen-Share Stage
Aligned stage header inset, subtle bottom border separating the stage from the chat, and rounded stage frame.

| Before | After |
| :---: | :---: |
| ![Screen stage before](docs/changelog/ui-polish/screen-stage-before.png) | ![Screen stage after](docs/changelog/ui-polish/screen-stage-after.png) |

#### Dock Dialog
Fixed full-width stretched `Done` button via the shared right-aligned bordered footer, and differentiated `1 px` unselected vs. `2 px` selected monitor tiles.

| Before | After |
| :---: | :---: |
| ![Dock dialog before](docs/changelog/ui-polish/dialog-dock-before.png) | ![Dock dialog after](docs/changelog/ui-polish/dialog-dock-after.png) |

#### Host-Key Warning Dialog
Bordered monospace fingerprint containers and separated dialog footer.

| Before | After |
| :---: | :---: |
| ![Host key dialog before](docs/changelog/ui-polish/dialog-hostkey-before.png) | ![Host key dialog after](docs/changelog/ui-polish/dialog-hostkey-after.png) |

#### Settings Dialog
Underlined `Audio` / `General` column headers and separated dialog footer.

| Before | After |
| :---: | :---: |
| ![Settings dialog before](docs/changelog/ui-polish/dialog-settings-before.png) | ![Settings dialog after](docs/changelog/ui-polish/dialog-settings-after.png) |

#### Custom Emojis Dialog
Medium `32 px` `Add …` button and bordered emoji list container with padded rows.

| Before | After |
| :---: | :---: |
| ![Custom emojis dialog before](docs/changelog/ui-polish/dialog-emojis-before.png) | ![Custom emojis dialog after](docs/changelog/ui-polish/dialog-emojis-after.png) |
