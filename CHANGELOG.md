# Changelog

All notable changes to **echo** are documented in this file.

## v0.14.1 — 2026-12-23

A fix for the private network. The wire version stays `41`: clients and servers of v0.14.0 and v0.14.1 work together, only the client needs the update.

### Summary of Changes

- **Private network (`client`)**
  - Leaving a server and connecting again no longer leaves the private network stuck on yellow for over a minute. echo now keeps its network adapter until you close it and only disconnects it in between (echo-397).

## v0.14.0 — 2026-12-23

A private network between the members of a server, for LAN games and your own services. **Wire version is now `41`.** Server and clients have to be updated together; clients from v0.13.x cannot connect to a v0.14.0 server and the other way round.

### TL;DR

- **Private network:** switch it on and reach other members at fixed addresses, as if you were on the same home network. Windows only for now.
- **Profiles:** the card shows the address of everyone online, ready to copy.

### Summary of Changes

- **Private network (`client`, `server`, `ui`)**
  - Every member gets a fixed address on the first join and keeps it. It is off until you turn it on; the button is next to the connection dot (echo-390, echo-393).
  - It runs over the same port as everything else. Only traffic to other members goes through it; the rest of your internet traffic does not (echo-391).
  - LAN search of games works, because broadcasts reach everyone on the network (echo-391).
  - Windows asks for administrator rights once per session. The network adapter disappears with echo, even after a crash (echo-392).
  - Guests cannot use it. Two computers with the same key take turns: the newest one wins (echo-391, echo-392).
  - The tree marks everyone who can be reached right now, and the profile card shows their address (echo-393).
- **Server (`server`)**
  - `--vpn false` turns the private network off, `--vpn-subnet 10.77.0.0/16` picks its addresses. Otherwise the server draws a network once. It needs no extra rights (echo-390).

**Good to know:** members on the network can reach services and shares on your computer. Traffic is encrypted to the server, not end to end; whoever runs the server could read unencrypted content. If a game finds nobody, allow it in the Windows firewall for public networks too.

**New in this version and little tested so far:** the network was measured on one computer, not yet across different home networks. Please report what does not work.

**Upgrading a server:** make a backup first.

The Windows client embeds [Wintun](https://www.wintun.net/) by WireGuard LLC, unmodified and under its own license.

### Screenshots

| Private network | Address on the profile |
| :---: | :---: |
| ![Dialog with the switch, the own address and the others on the network](docs/changelog/v0.14.0/private-network.png) | ![Profile card with the address to copy](docs/changelog/v0.14.0/profile-address.png) |

| Narrow |
| :---: |
| ![The same dialog in the narrow window](docs/changelog/v0.14.0/private-network-mobile.png) |

## v0.13.0 — 2026-12-23

Videos in chat and timeline, played right where they were posted. **Wire version is now `40`.** Server and clients have to be updated together; clients from v0.12.x cannot connect to a v0.13.0 server and the other way round.

### TL;DR

- **Videos:** send them in chat, posts and comments, and play them in place or across the whole window.
- **Cinema:** movies with an Opus audio track now have sound.

### Summary of Changes

- **Videos (`client`, `ui`, `server`)**
  - Pick, paste or drop up to 10 videos per message. They go into the shared file area in the background; the message links them with a still picture and the length (echo-386).
  - The player has a seek bar, volume and a large view with keys: space, arrow keys and Esc. One video plays at a time, and it stops when it is out of sight (echo-386).
  - MP4, MOV and MKV with H.264 or H.265 work, including upright phone videos. Anything else is refused before the upload (echo-386).
  - Deleting the file in the file area ends the video; the message stays (echo-386).
  - Running uploads of images and videos can be cancelled (echo-386).
- **Cinema (`video`)**
  - Movies with an Opus audio track are no longer silent (echo-387).

**Upgrading a server:** make a backup first.

### Screenshots

| Playing in chat | In the timeline |
| :---: | :---: |
| ![A video playing in the chat](docs/changelog/v0.13.0/video-chat.png) | ![Post with a video in the timeline](docs/changelog/v0.13.0/video-timeline.png) |

## v0.12.0 — 2026-12-22

The host keeps control of their movie, and the whole server shares one file area. **Wire version is now `39`.** Server and clients have to be updated together; clients from v0.11.x cannot connect to a v0.12.0 server and the other way round.

### TL;DR

- **Cinema:** only the streamer can play, pause, seek and switch the audio track. They can let everyone join in, and take the control back at any time.
- **Files:** there is one file area for everyone, no matter which channel you are in.

### Summary of Changes

- **Cinema (`client`, `ui`, `server`)**
  - A switch in the streamer's bar shares the control. Every new movie starts locked, and the server refuses commands without permission (echo-383).
  - Viewers keep their own volume, the pop-out window and fullscreen (echo-383).
  - In the narrow window the audio track is an icon, so all buttons fit (echo-383).
- **Files (`server`, `client`)**
  - Files stay when a channel is deleted (echo-384).
  - Existing channel files move over at the first start of the new server. If a name is already taken, the entry gets a number, such as `plan (2).txt` (echo-384).
  - Dragging files onto a channel is gone; dragging into folders still works (echo-384).

**Upgrading a server:** make a backup first. After the first start an older server no longer finds the moved files.

### Screenshots

| Watching | Streaming, control shared |
| :---: | :---: |
| ![Movie of someone else with locked controls](docs/changelog/v0.12.0/cinema-viewer-desktop.png) | ![Own movie with the control shared with everyone](docs/changelog/v0.12.0/cinema-host-desktop.png) |

| Watching, narrow | Streaming, narrow |
| :---: | :---: |
| ![Locked controls in the narrow window](docs/changelog/v0.12.0/cinema-viewer-mobile.png) | ![The streamer's bar in the narrow window](docs/changelog/v0.12.0/cinema-host-mobile.png) |

| Files |
| :---: |
| ![The file area of the server](docs/changelog/v0.12.0/files-desktop.png) |

## v0.11.0 — 2026-12-22

Gives the server a picture of its own. **Wire version is now `37`.** Server and clients have to be updated together; clients from v0.10.x cannot connect to a v0.11.0 server and the other way round.

### TL;DR

- **Server picture:** it replaces the initials at the top left and on the start page. Without a picture the initials stay.
- **Admins change it** by clicking the picture or with "Server picture …" in the server menu. Everyone sees the change at once.

### Summary of Changes

- **Server (`server`, `protocol`)**
  - The picture is stored on the server and survives a restart. Only admins and owners can set or remove it, once every 30 seconds (echo-379).
- **Server Picture (`client`, `ui`)**
  - It is prepared like a profile picture: cropped to a centered circle and scaled down on your machine, without metadata and as a still.
  - The dialog only saves with "Apply". If the server refuses, the dialog stays open and says why.
  - The start page shows the picture each saved server had last, even without a connection (echo-379).

### Screenshots

| Main window | Server picture |
| :---: | :---: |
| ![Main window with the server picture at the top left](docs/changelog/v0.11.0/header-desktop.png) | ![Dialog to change the server picture](docs/changelog/v0.11.0/dialog-desktop.png) |

| Start page, narrow | Dialog, narrow |
| :---: | :---: |
| ![Start page with server pictures in the narrow window](docs/changelog/v0.11.0/start-mobile.png) | ![Dialog in the narrow window](docs/changelog/v0.11.0/dialog-mobile.png) |

## v0.10.1 — 2026-12-22

Stops animated pictures from filling the memory. **Wire version stays `36`.** Only the client changes; the server can stay on v0.10.0. Install it by hand: the update dialog only appears when the wire version differs.

### TL;DR

- **Far less memory with GIFs:** a single long GIF could take 1.3 GB, or twice that. In a test with that GIF the client now stays at about 130 MB.

### Summary of Changes

- **Animated Pictures (`ui`)**
  - GIFs and animated WebP pictures are decoded one frame ahead while they are visible, instead of all frames at once (echo-380).
  - Pictures in the thread drawer and in the image viewer are freed after use; before, they stayed in memory until echo was closed (echo-380).

## v0.10.0 — 2026-12-22

Gives everyone a face: profile pictures, a profile card on hover and next to private chats, and a dialog to edit your own profile. **Wire version is now `36`.** Server and clients have to be updated together; clients from v0.9.0 cannot connect to a v0.10.0 server and the other way round.

### TL;DR

- **Profile pictures:** they replace the colored circles in the server tree, chat, timeline, streams and the bar at the screen edge. Without a picture the circle stays.
- **Profile card:** hover over a picture to see who someone is, with buttons to write or poke. In a private chat the full card stands on the right.
- **Your profile:** click your own picture at the bottom left to set picture, color and a short text. It applies to this server only.

### Summary of Changes

- **Server (`server`, `protocol`)**
  - Profiles are stored per server and announced to everyone. Existing archives are migrated on the first start; make a backup first, because older servers may not open them afterwards (echo-372).
  - A profile picture can be changed once every 30 seconds.
- **Profile Pictures (`client`, `ui`)**
  - Pictures are cropped to a centered circle and scaled down on your machine before the upload. Rotation is applied, metadata such as the location is removed, and animated pictures become stills (echo-373, echo-374).
- **Your Profile (`ui`)**
  - The dialog shows a live preview and only saves with "Apply". If the server refuses, the dialog stays open and says why.
  - Moderators can remove the picture or text of others in the person menu (echo-375).
- **Profile Card (`ui`)**
  - The small card stays open while the mouse is on the picture or the card. In the bar at the screen edge there are only pictures.
  - A private chat names the person in the header. The full card shows the text, current channel, member since, role and the last two posts; "Show all" filters the timeline by that person. In a narrow window it opens as a dialog (echo-376).
  - The conversation tabs name the channel and show the picture of the person.

### Screenshots

| Private chat | Card on hover |
| :---: | :---: |
| ![Private chat with the profile card on the right](docs/changelog/v0.10.0/private-desktop.png) | ![Small profile card over a picture in the chat](docs/changelog/v0.10.0/hover-desktop.png) |

| Your profile | Narrow window |
| :---: | :---: |
| ![Dialog to edit your own profile](docs/changelog/v0.10.0/own-desktop.png) | ![The same dialog in the narrow window](docs/changelog/v0.10.0/own-mobile.png) |

| Private chat, narrow | Card as a dialog |
| :---: | :---: |
| ![Private chat in the narrow window](docs/changelog/v0.10.0/private-mobile.png) | ![Profile card as a dialog in the narrow window](docs/changelog/v0.10.0/card-mobile.png) |

## v0.9.0 — 2026-12-22

Gives the dark theme a calmer look without lines, lets you tint the background with a color of your own, and replaces the footer with a ping dot that opens a connection dialog. **Wire version stays `35`.** Only the client changes; the server can stay on v0.8.2. Install it by hand: the update dialog only appears when the wire version differs.

### TL;DR

- **Dark without lines:** surfaces are told apart by brightness instead of borders.
- **Your accent color:** pick a color in the settings; it gently tints the background of chat, timeline and files.
- **Ping dot instead of the footer:** green, yellow or red at the bottom of the app bar. Hover shows the ping, a click opens graphs of the last 60 seconds.

### Summary of Changes

- **Dark Theme (`ui`)**
  - The main window has no borders and separator lines any more. The channel header is as dark as the channel tree, and messages and the chat input are translucent. The line between channel groups, the green speaking ring and the borders in dialogs stay. The light theme keeps its colors and lines (echo-365).
- **Accent Color (`ui`, `client`)**
  - Settings › General has a color picker with eleven quick colors, the palette and a hex field. Only the hue is taken from your choice: the background is equally dark for every color, so text stays readable. Without a choice it is a neutral grey. Dark theme only; the cinema stays neutral (echo-366, echo-370).
- **Connection (`session`, `client`, `ui`)**
  - The client now measures the ping every second instead of every ten and keeps the last minute (echo-367).
  - The dot turns yellow from 80 ms and red from 200 ms. In the narrow window it sits at the right end of the tabs.
  - The dialog shows ping, jitter, loss, time connected and data rate, with graphs that name the value under the mouse, and copies everything as text. Loss covers sent packets only.
  - The footer is gone in both themes. Running transfers show as a ring on the files icon, the used storage is in the files view, and the version is in the dialog and on the welcome page (echo-368).

### Before / After Detail Comparisons

#### Desktop and Narrow Window: Dark Theme
No lines, no footer, and the ping dot at the bottom left.

| Before | After |
| :---: | :---: |
| ![Dark desktop chat with lines and footer](docs/changelog/v0.9.0/chat-desktop-before.png) | ![Dark desktop chat without lines and footer](docs/changelog/v0.9.0/chat-desktop-after.png) |
| ![Dark narrow chat with lines and footer](docs/changelog/v0.9.0/chat-mobile-before.png) | ![Dark narrow chat without lines and footer](docs/changelog/v0.9.0/chat-mobile-after.png) |

#### Accent Color
| Cherry | Blue |
| :---: | :---: |
| ![Chat with a cherry background](docs/changelog/v0.9.0/accent-cherry.png) | ![Timeline with a blue background](docs/changelog/v0.9.0/accent-blue.png) |

#### Connection Dialog
| Desktop | Narrow |
| :---: | :---: |
| ![Connection dialog with graphs](docs/changelog/v0.9.0/connection-desktop.png) | ![Connection dialog in the narrow window](docs/changelog/v0.9.0/connection-mobile.png) |

## v0.8.2 — 2026-12-21

Makes the server lighter: chat history loads faster and shared screens need less memory per viewer. **Wire version stays `35`.** Only the server changes; clients from v0.8.1 can stay.

### TL;DR

- **Faster chat history:** a full page of 200 messages takes about 0.5 ms on the server instead of 7 ms, and no longer holds up everyone else for that long.
- **Less memory per viewer:** all viewers of a stream share one copy of each picture.

### Summary of Changes

- **Server (`server`)**
  - The reactions of a history page come from one query instead of one per message (echo-363).
  - Pictures and control messages are handed to QUIC without a copy per receiver; stream sound sent as datagrams is forwarded without a copy (echo-363).

## v0.8.1 — 2026-12-21

Gives screen sharing a second try when Windows refuses to start the capture. **Wire version stays `35`.** Install it by hand: the update dialog only appears when the wire version differs. Includes everything from v0.8.0.

### TL;DR

- **Second try for screen sharing:** if the capture does not start with echo's settings, echo starts it once more without them instead of giving up.

### Summary of Changes

- **Screen Capture (`video`)**
  - If the capture does not start with echo's cursor, border and update interval settings, it starts once more with the Windows defaults. The yellow border may then be visible; echo still keeps the frame rate itself (echo-354).

## v0.8.0 — 2026-12-20

Makes watching a shared screen smooth: the picture keeps its full frame rate while a game has the focus, and short hiccups on the line no longer stutter. **Wire version stays `35`.** Install it by hand: the update dialog only appears when the wire version differs.

### TL;DR

- **Full frame rate in the background:** the stream preview showed about 25 fps while another window had the focus, although 55 fps arrived. It now draws every frame.
- **Smooth screens:** foreign screens play a little behind the line, 400 ms at first and up to 5 s on a bad line, so bursts and short gaps no longer stutter. The sound plays with the delayed picture.

### Summary of Changes

- **Frame Rate (`ui`)**
  - GPUI throttles inactive windows to about 30 fps. The main window and the cinema pop-out turn that off, so a preview next to a focused game shows every frame instead of ~25 uneven ones (echo-359).
- **Screen Playback (`client`, `audio`)**
  - Encoded packets wait on a timeline that follows the sender's clock. It starts at 400 ms, grows by the lateness of a packet that misses its slot (at most 5 s) and shrinks again after calm phases. A still screen sends nothing and is no stall (echo-360).
  - The viewer drives the picture clock, so the stream's sound follows the delayed picture. The screen sound is now stamped on the video's clock, and the music mixer holds up to 6.4 s of sound waiting for its picture.
  - Missing packets ask for a keyframe at once, not only when the gap comes up on the timeline.
  - The overlay shows the current delay as buffer.

## v0.7.0 — 2026-12-20

Lets the client update itself to the version a newer server runs, with one click, and replaces the native title bar with one in echo's own colors. **Wire version stays `35`.** This is the first version with the updater: everyone installs it by hand once, later versions come through the dialog.

### TL;DR

- **Update by click:** if a newer server refuses your version, echo offers "Update to 0.8.0", downloads exactly that version, checks it and restarts into the same server.
- **Own title bar:** the window draws its title bar in the app's colors instead of the system's.

### Summary of Changes

- **Update to the Server's Version (`server`, `protocol`, `client`, `ui`)**
  - On a version mismatch the server now answers with its version and app version instead of a text. `Open`, `Challenge` and `Reply` are frozen by a byte test, so every client, old or new, can read which version the server wants.
  - If the server is newer, a dialog shows "The server runs echo X, you have Y" with **Update to X**. On Windows it downloads `echo-X-windows-x64.exe` and its `.sha256` from the GitHub release `vX`, rejects the file if the checksum differs, swaps the running file, restarts and reconnects to the last server.
  - The client never searches for updates by itself and never downgrades; an older server only gets the hint for its operator. Linux and macOS get a link to the release page, as there is no client build for them yet.
  - The download uses the system `curl` (on Windows the one in `System32`, `https` only), so the client carries no second TLS stack (echo-358).
- **Title Bar (`ui`)**
  - The window drops the system title bar and draws gpui-kit's title bar in echo's colors. Dragging, double click, the window buttons with Windows snap layouts, the Linux frame and the macOS traffic lights work as before (echo-356).

### Before / After Detail Comparisons

#### Desktop and Narrow Window: Title Bar
The title bar now belongs to the window and follows light and dark mode.

| Before | After |
| :---: | :---: |
| ![Desktop chat without own title bar](docs/changelog/v0.7.0/chat-desktop-before.png) | ![Desktop chat with the themed title bar](docs/changelog/v0.7.0/chat-desktop-after.png) |
| ![Narrow chat without own title bar](docs/changelog/v0.7.0/chat-mobile-before.png) | ![Narrow chat with the themed title bar](docs/changelog/v0.7.0/chat-mobile-after.png) |

#### Update Dialog
A newer server asks for its version; one click downloads, checks and installs it.

| Offer | Downloading |
| :---: | :---: |
| ![Update dialog offering the server's version](docs/changelog/v0.7.0/update-desktop.png) | ![Update dialog while downloading](docs/changelog/v0.7.0/update-loading-desktop.png) |

## v0.6.0 — 2026-12-20

Sends many images as one chat message without timeouts, shows how far image uploads are, and reworks the main layout into a single top navigation, a sticky command bar and a small app footer. **Wire version `34` → `35`: update server and clients together.**

### TL;DR

- **40 images, one message:** images go up one after another and appear together as one message with text, instead of 40 single messages where many timed out.
- **Upload progress:** chat, new post and comment box show "Image 13 of 40", failures and a bar over all images.
- **Cinema like YouTube:** the movie controls lie in the picture and fade out when the mouse rests.
- **New layout:** one top navigation (server, channel, streams, members), the voice buttons in a command bar at the bottom of the tree, and an app footer with connection, live ping, transfers and version.

### Summary of Changes

- **Chat Albums (`protocol`, `server`, `storage`, `session`, `ui`)**
  - Uploading many chat images no longer starts all uploads at once; each upload ticket is fetched only when its upload starts, so none expires after 60 s.
  - The server holds uploaded images until the client sends one `SendChat` naming them; text and up to 50 images form a single message (more are split into several). A refused image drops out with its file name, the rest still appears.
  - The archive keeps the first image in `messages.image` and the others in the new `message_images` table, so existing archives open unchanged.
  - The chat shows such a message as text above an image grid with "+N"; a click opens the viewer and pages through all images.
  - `WIRE_VERSION` is now `35` (echo-345).
- **Upload Progress (`ui`)**
  - Above the chat input, the post composer and the comment box: spinner, "Image 13 of 40 is being sent …", failures in red and a progress bar across all images. The duplicate "28 images are being sent …" placeholder is gone (echo-346).
- **Cinema Controls as Overlay (`ui`)**
  - The movie transport bar (seek, play/pause, skip, audio track, volume, pop-out, fullscreen) now lies inside the video like on YouTube and fades out 2.5 s after the mouse stops moving over the picture; it stays while hovered or paused. Fullscreen already worked this way. In the narrow window the video runs edge to edge (echo-352).
- **Layout Rework (`ui`)**
  - **Top navigation:** server block (avatar, name, status, menu) and channel header (name, path, streams, members) share one row above tree and content, with room for dropdowns such as the upcoming notification bell. Both halves are the heads of the splitter's two columns, so the divider is the tree's own edge and moves with it.
  - **Command bar:** own avatar and name plus microphone, sound, away and settings sit together in a raised card at the bottom of the channel tree, always visible. The separate button row at the top and the name row at the bottom are gone. The chat input uses the same floating card (height, border, radius, shadow) and lines up with it.
  - **App footer:** one line of small text below everything: connection dot, live ping, running image uploads and file transfers, a text of the active app (Files: used storage) and the client version. The ping moved there from the server status line; the storage bar left the files view, which now shows a bottom strip only while a transfer runs.
  - **Welcome page:** without a connection there is no tree, server block or command bar any more, only the favorites, a settings button and the footer. "Not connected" is gone from the server header, the command bar and the footer.
  - **Narrow window (400 px):** server on top, tabs, the same command bar at the bottom and a compact footer with the ping only (echo-348).

### Before / After Detail Comparisons

#### Desktop Chat: Top Navigation, Command Bar, App Footer and Albums
Server and channel share one top row, the voice buttons move into the command bar at the bottom of the tree, and the new footer shows connection and ping. Jaina's three screenshots arrive as one message with text and an image grid.

| Before | After |
| :---: | :---: |
| ![Desktop chat before the layout rework](docs/changelog/v0.6.0/chat-desktop-before.png) | ![Desktop chat with top navigation, command bar, app footer and an album message](docs/changelog/v0.6.0/chat-desktop-after.png) |

#### Desktop Timeline
The timeline keeps its content; the channel header joins the top navigation and the command bar and footer frame the window.

| Before | After |
| :---: | :---: |
| ![Desktop timeline before the layout rework](docs/changelog/v0.6.0/timeline-desktop-before.png) | ![Desktop timeline after the layout rework](docs/changelog/v0.6.0/timeline-desktop-after.png) |

#### Desktop Files and Cinema
Files actions and the stream button stay on the right of the top navigation; the used storage moves from the files view into the footer. The cinema stage keeps its full height above the footer.

| Before (Files) | After (Files) |
| :---: | :---: |
| ![Desktop files before](docs/changelog/v0.6.0/dateien-desktop-before.png) | ![Desktop files after](docs/changelog/v0.6.0/dateien-desktop-after.png) |

| Before (Cinema) | After (Cinema) |
| :---: | :---: |
| ![Desktop cinema before](docs/changelog/v0.6.0/kino-desktop-before.png) | ![Desktop cinema with controls as overlay in the video](docs/changelog/v0.6.0/kino-desktop-after.png) |

| Before (Narrow Cinema) | After (Narrow Cinema) |
| :---: | :---: |
| ![Narrow cinema before](docs/changelog/v0.6.0/kino-mobile-before.png) | ![Narrow cinema edge to edge with overlay controls](docs/changelog/v0.6.0/kino-mobile-after.png) |

#### Welcome (Not Connected)
Without a connection the empty tree, server block and command bar disappear; only the favorites, a settings button and the footer with the version remain.

| Before | After |
| :---: | :---: |
| ![Desktop welcome before](docs/changelog/v0.6.0/getrennt-desktop-before.png) | ![Desktop welcome after](docs/changelog/v0.6.0/getrennt-desktop-after.png) |

| Before (Narrow) | After (Narrow) |
| :---: | :---: |
| ![Narrow welcome before](docs/changelog/v0.6.0/getrennt-mobile-before.png) | ![Narrow welcome after](docs/changelog/v0.6.0/getrennt-mobile-after.png) |

#### Narrow Window: Command Bar and Compact Footer
The button row under the server header is gone; the command bar sits at the bottom, the footer shows the ping.

| Before (Channel Tree) | After (Channel Tree) |
| :---: | :---: |
| ![Narrow channel tree before](docs/changelog/v0.6.0/tree-mobile-before.png) | ![Narrow channel tree after](docs/changelog/v0.6.0/tree-mobile-after.png) |

| Before (Chat) | After (Chat) |
| :---: | :---: |
| ![Narrow chat before](docs/changelog/v0.6.0/chat-mobile-before.png) | ![Narrow chat after](docs/changelog/v0.6.0/chat-mobile-after.png) |

| Before (Timeline) | After (Timeline) |
| :---: | :---: |
| ![Narrow timeline before](docs/changelog/v0.6.0/timeline-mobile-before.png) | ![Narrow timeline after](docs/changelog/v0.6.0/timeline-mobile-after.png) |

#### New: Upload Progress
40 images going up as one message: image 13 is on its way, one failed, the bar covers all of them. The footer sums it up as "Images 12/40".

| Desktop | Narrow |
| :---: | :---: |
| ![Upload progress above the chat input on desktop](docs/changelog/v0.6.0/senden-desktop.png) | ![Upload progress above the chat input in the narrow window](docs/changelog/v0.6.0/senden-mobile.png) |

### Known Limitations

- The footer does not show voice jitter and packet loss yet (echo-349), and clicking it opens no details yet.
- The notification bell in the top navigation follows with the notification center (echo-350); the approvals button stays in the channel header until then.

## v0.5.1 — 2026-12-20

Server-only fix. Clients of v0.5.0 keep working; wire version stays `34`.

### Summary of Changes

- **Radio Without Echo (`server`)**
  - Whoever streams system or program audio as radio no longer gets it back from the server. Before, the streamer heard their own music twice, the second time with network delay. Radio now works like screen sound: only other listeners receive it (echo-343).

## v0.5.0 — 2026-12-20

Moves screen and game streaming onto the GPU's video engine: hardware H.265/H.264 encode and decode via Vulkan Video (Windows/Linux) and VideoToolbox (macOS), with a CPU fallback for H.264. Adds a stream info overlay, routes your own stream preview through the server, lets moderators move people into any channel, and brings per-person volume, radio streams in the cinema tab, 5 fps sharing and server approvals. **Wire version `32` → `34`: update server and clients together.** Details: [docs/hardware-video.md](docs/hardware-video.md).

### TL;DR

- **Encode `gpu265 → gpu264 → cpu264`**, decode H.265 `gpu265` and H.264 `gpu264 → cpu264`. Everything stays in Rust: no FFmpeg, no Media Foundation, no DLL.
- **Measured** on an RTX 4090 at 1080p60 with a local server: ~56 fps, 1.7 ms encode, 2.6 ms decode, ~1.75 Mbit/s.
- **Stream info overlay** (`i` or the info button): codec, GPU/CPU per side, resolution, FPS, RX/TX bitrate, RFC 3550 jitter, loss, drops, keyframe requests, encode/decode time and cinema buffer.
- **Move people** by dragging them onto a channel in the tree, or via "Move to" in the person menu.

### Summary of Changes

- **Hardware Video Encode & Decode (`video`)**
  - Hardware H.264 and H.265 encoding through `gpu-video`, falling back mid-stream to the next stage if the hardware encoder fails.
  - Hardware H.264 and H.265 decoding with automatic codec switching per packet; H.264 falls back to `rusty_h264` on the CPU.
  - The GPU device and its capabilities are probed once per process, so quality, FPS and stream changes do not reinitialize Vulkan.
  - After packet loss the CPU decoder now starts fresh, so viewers without a video engine recover at the next keyframe instead of staying broken.
- **Codec Signaling (`protocol`)**
  - Every `VideoFrame` carries its codec (byte 11, bit 1). `WIRE_VERSION` is now `34`.
- **Own Preview Over the Network (`client`, `server`)**
  - Your own screen and cinema preview now go through the server and the regular viewer decoder, so you see exactly what viewers see.
  - The server no longer sends your own screen audio back to you (no echo); cinema hosts still get picture and film audio in sync.
- **Move People Into Any Channel (`ui`)**
  - Moderators drag a person onto any channel row, or pick a channel from the new "Move to" submenu (for touch and the narrow window). Dragging yourself joins the channel; passwords are still asked.
- **Voice, Radio & Sharing (`client`, `audio`)**
  - Per-person voice volume (0–200 %) and local mute, remembered across sessions.
  - System and program audio ("Radio") streams live in the cinema tab, with a listen toggle and per-source and master volume.
  - New 5 fps option for screen sharing.
- **Server Approvals (`server`, `protocol`)**
  - Servers can require approval for unknown keys (`--require-approval`); moderators approve or reject waiting keys in a dialog. This raised `WIRE_VERSION` to `33`.
- **Dependencies (`deps`)**
  - `gpu-video` comes from the fork `nhh/smelter` until H.265 decoding ([software-mansion/smelter#2395](https://github.com/software-mansion/smelter/pull/2395)) is merged upstream.

### Stream Info Overlay

Live end-to-end run on Windows with an RTX 4090: `gpu265` on both sides at 1080p.

| Sender (own preview over the network) | Viewer |
| :---: | :---: |
| ![Sender overlay: H.265, encode and decode on the GPU, 1920x1080 at 56 fps](docs/changelog/v0.5.0/stream-stats-sender.png) | ![Viewer overlay: H.265 decoded on the GPU, 1920x1080 at 55 fps](docs/changelog/v0.5.0/stream-stats-viewer.png) |

### Known Limitations

- A viewer without hardware H.265 decoding cannot watch an H.265 stream yet; there is no `cpu265` and the sender does not fall back to H.264 for such viewers (echo-340).
- The cinema host still encodes on the CPU (`rusty_h264`).
- Tested on Windows/NVIDIA (end to end) and Apple M5 (gpu-video tests only); Linux, AMD and Intel are not tested yet.

## v0.4.9 — 2026-12-19

Cleans up redundant borders across the UI following a surface-or-border hierarchy, moves the desktop app navigation rail to the far left edge, and unifies the sidebar and mobile header chrome. Wire version stays at `32`; no server update required.

### Summary of Changes

- **Far-Left Desktop App Rail & Calmer Sidebar Chrome (`ui`)**
  - Moved the desktop app navigation rail (`Timeline`, `Chat`, `Files`, `Cinema`) to the far left edge on the `tab_bar` surface so only a single crisp border separates the channel tree from main content.
  - Collapsed stacked horizontal dividers between the server header, action bar, and mobile tab bar into a single clean separator beneath the header zone (desktop: 1 divider instead of 2; mobile: 1 instead of 3).
  - Removed the misaligned top divider above the sidebar `self_bar` footer and added vertical breathing room at the top of the channel tree.
- **Border Cleanup Across Surfaces & Media (`ui`)**
  - Removed redundant 1 px borders on elements that already have distinct background fills: chat message bubbles, channel header member pills, timeline `#channel` tags and comment bubbles, cinema action/paused pills and pop-out card, empty-state icon badges, settings hint boxes/switch dividers, and host-key fingerprint boxes.
  - Styled inactive reaction pills as soft muted chips with a subtle primary outline only on active user reactions.
  - Removed resting borders around chat/timeline images, GIFs, image grids, and the black cinema stage canvas (stream gallery cards highlight with the accent border on hover).

### Before / After Detail Comparisons

#### Desktop Chat & Sidebar: Far-Left App Rail, Unified Header & Borderless Surfaces
The app rail now anchors the far left edge, stacked sidebar header dividers collapse into one, and chat bubbles, reaction pills, images, and the member pill drop redundant 1 px outlines.

| Before | After |
| :---: | :---: |
| ![Desktop chat and sidebar before border cleanup and rail relocation](docs/changelog/v0.4.9/chat-desktop-before.png) | ![Desktop chat and sidebar with far-left app rail and cleaner surfaces](docs/changelog/v0.4.9/chat-desktop-after.png) |

#### Desktop Timeline: No Nested Borders Inside Cards
Comment bubbles, `#channel` tags, and post images sit cleanly inside timeline cards without nested borders or extra dividers.

| Before | After |
| :---: | :---: |
| ![Desktop timeline before border cleanup](docs/changelog/v0.4.9/timeline-desktop-before.png) | ![Desktop timeline after border cleanup and far-left rail](docs/changelog/v0.4.9/timeline-desktop-after.png) |

#### Desktop Cinema: Cleaner Stage & Header Chrome
The theater canvas and playback status pill drop unnecessary outlines while the single sidebar edge aligns cleanly with the stage.

| Before | After |
| :---: | :---: |
| ![Desktop cinema before cleanup](docs/changelog/v0.4.9/kino-desktop-before.png) | ![Desktop cinema after cleanup](docs/changelog/v0.4.9/kino-desktop-after.png) |

#### Mobile Channel Tree & Timeline: Single Header Divider
Removing intermediate horizontal dividers between server header, action buttons, and app tabs leaves a single crisp header boundary and calmer footer.

| Before (Channel Tree) | After (Channel Tree) |
| :---: | :---: |
| ![Mobile channel tree with stacked header dividers](docs/changelog/v0.4.9/chat-mobile-before.png) | ![Mobile channel tree with unified header zone](docs/changelog/v0.4.9/chat-mobile-after.png) |

| Before (Timeline) | After (Timeline) |
| :---: | :---: |
| ![Mobile timeline before cleanup](docs/changelog/v0.4.9/timeline-mobile-before.png) | ![Mobile timeline after cleanup](docs/changelog/v0.4.9/timeline-mobile-after.png) |

## v0.4.8 — 2026-12-19

Eliminates periodic 2-second streaming stutters over Wi-Fi/LTE and configures large kernel UDP buffers and faster BBR startup on both client and server. Wire version stays at `32`.

### Summary of Changes

- **Smooth Keyframe Pacing & Stream Continuity (`echo-media`, `echo-core`)**
  - Raised periodic `KEYFRAME_INTERVAL` from `2 s` to `10 s` (new viewers and packet drops already trigger immediate on-demand `KeyframeRequest`), eliminating regular 2-second IDR keyframe bursts over Wi-Fi/LTE.
  - Restricted QUIC video uplink uni-stream reset/reopen to actual backpressure drops (`dropped == true`) so healthy periodic keyframes never race or drop trailing P-frames.
- **4 MB Kernel UDP Socket Buffers & Server Streaming Tuning (`echo-core`, `echo-server`)**
  - Configured `4 MB` UDP send/receive socket buffers via `socket2` on both `echo-server` and `echo-core` control/media sockets, eliminating kernel packet drops on keyframe bursts caused by Windows' `64 KB` and Linux' `212 KB` defaults.
  - Tuned BBR `initial_window` (`128 KB`), `initial_rtt` (`40 ms`), and QUIC datagram buffers (`256 KB`) on client and server for instant full-rate video startup.
  - Reused a `BytesMut` scratch buffer in `echo-server`'s `read_video` loop instead of zero-allocating per frame.
- **Faster Windows MSI Release Builds (`ci`, `Cargo.toml`)**
  - Switched `[profile.release]` to parallel ThinLTO (keeping `codegen-units = 1` for `rusty_h264` and `echo-media`), added a `main`-branch `Release-Cache` workflow with a shared `windows-release` cache key inherited by `v*` tag releases, and added Windows Defender exclusions for CI build paths.

## v0.4.7 — 2026-12-19

Eliminates QUIC video congestion/Head-of-Line blocking and removes major per-frame allocations and thread spawns across both the capture and viewer video pipelines for smoother 60 fps streaming. Wire version stays at `32`.

### Summary of Changes

- **QUIC Transport & Anti-Congestion (`echo-core`, `echo-server`)**
  - Enabled **BBR congestion control** (`quinn::congestion::BbrConfig`) and bounded send windows (`512 KB` for Screen/Game, `2 MB` for Cinema, `4 MB` on the server) to prevent multi-second QUIC bufferbloat on packet loss or Wi-Fi jitter.
  - Matched client control connection receive windows (`16 MB` stream / `32 MB` connection) to server and data links so viewers are never flow-control throttled on higher-RTT links.
  - Isolated video GOPs on independent QUIC unidirectional streams with immediate `reset()` on drop/congestion and sequence guards against late frames from older GOPs, eliminating Head-of-Line blocking across keyframes.
  - Switched companion screen/cinema audio from 50 reliable uni-streams/s to **unreliable QUIC datagrams** (with uni-stream fallback and server-side media datagram support).
  - Delivered received video payloads zero-copy as `bytes::Bytes` using a reusable `BytesMut` receive buffer and lock-free `ArcSwap` sink lookup.
- **Zero-Alloc & Hotpath CPU Optimizations (`echo-media`, `echo-client`)**
  - Replaced per-frame `std::thread::scope` OS thread spawning in `bgra_to_i420` / `i420_to_bgra` with a persistent 4-thread `rayon` worker pool and vectorized 1:1 `bgra_to_i420` via `as_chunks`.
  - Switched `VideoEncoder` to a pre-allocated reusable output scratch buffer (`encode_borrowed`), recycled `rusty_h264::Decoder` YUV planes via `recycle_frame`, and stopped `is_keyframe` at the first VCL slice NAL instead of scanning full P-frame payloads.
  - Moved decoded BGRA frames directly into `gpui::RenderImage` on the decoder/prep thread, eliminating the 8.3 MB/frame (`~500 MB/s` at 60 fps) `bgra.clone()` on the GPUI main thread and halving per-frame viewer RAM.
  - Replaced fallible `Work::Gap` / `Work::Restart` channel sends in `screen::Viewer` and `cinema::Viewer` with atomic flags so queue overflows and stream switches are never lost.

## v0.4.6 — 2026-12-19

Adds 60 fps game streaming with turbo H.264 encoding, zero-allocation capture buffer recycling, and companion desktop/game audio via WASAPI Process Loopback. Wire version stays at `32`; update the server as well so viewers receive screen-stream audio.

### Summary of Changes

- **60 FPS Game Streaming & Turbo H.264 (`echo-media`, `echo-client`)**
  - Enabled `rusty_h264::set_turbo(true)` (~1.8× faster real-time H.264 encoding) and raised `MAX_BITRATE` from `8 Mbps` to `12 Mbps` for crisp 1080p60 / 1440p gameplay.
  - Added a BGRA capture buffer pool (`BgraPool`) in `screen/sender.rs` to eliminate per-frame 8 MB heap allocations (~480 MB/s churn at 1080p60).
  - Added live framerate switching (`15 / 30 / 60 fps`) without interrupting the stream for viewers, combined with the quality dropdown (`1080p · 60 fps`) in both the main stage and pop-out window.
- **Desktop & Game Audio Sharing (`echo-server`, `echo-client`)**
  - Enabled companion Opus audio forwarding for `StreamKind::Screen` on the server (`Stream::has_sound`), sending audio exclusively to active viewers so the streamer never hears an echo.
  - Wired WASAPI Process Loopback (`LoopbackCapture`) into screen sharing: sharing a monitor captures system audio excluding echo itself (`SystemWithoutEcho`), and sharing a window captures only that application and its child processes (`Program(pid)`).
  - Added a live audio-sharing toggle (`Volume2`/`VolumeX`) for `StageRole::OwnScreen` and viewer mute + volume controls for `StageRole::Screen` (in the desktop stage header and a compact mobile audio bar), localized across all 7 languages.

## v0.4.5 — 2026-12-19

Brings the Cinema video performance and resilience improvements to screen sharing, deduplicates video flow control across both features, and adds live quality selection for shared desktop streams.

### Summary of Changes

- **Faster, Parallel BGRA → I420 Conversion (`echo-media`)**
  - Added a direct 1:1 fast path (no floating-point scaling or division when source and target dimensions match), precomputed integer downscaling spans (`ScalePlan`), and 4-strip thread-scoped parallelism (`std::thread::scope`) to `bgra_to_i420`, matching `i420_to_bgra`.
- **2-Stage Screen Sharing Pipeline & Zero-Copy Local Preview**
  - Split screen sharing into decoupled `echo-screen-prep` (parallel BGRA → I420 into recycled `I420` buffers) and `echo-screen-encode` (`VideoEncoder` + `VideoUplink`) stages so conversion and encoding overlap instead of blocking each other on a single thread.
  - Passed captured BGRA frames zero-copy directly to the local own-screen preview stage (avoiding the `BGRA → I420 → BGRA` round-trip while keeping `i420_to_bgra` as a still-frame fallback).
- **Shared Video Flow Control & Live Screen Quality Selection**
  - Extracted shared `KeyframeGate`, `KeyframeCooldown` (750 ms upload-drop keyframe storm protection), and `VideoQuality::to_u8` / `from_u8` into `echo-media::video`, eliminating duplicated gate/cooldown logic across Cinema and Screen senders/viewers.
  - Reused the Cinema quality dropdown in the main and pop-out stage headers for `StageRole::OwnScreen`, allowing live switching between `480p`, `720p`, `1080p`, and `Source` while sharing your screen.

## v0.4.4 — 2026-12-19

Makes minimizing to the taskbar/system tray when closing the window configurable in Client Settings (disabled by default).

### Summary of Changes

- **Configurable “Keep in Taskbar” on Close**
  - Added `closeToTray` (`close_to_tray: bool`, default `false`) to client settings so closing the undocked window exits the application cleanly by default instead of staying hidden in the system tray.
  - Added the **Keep in taskbar when closing** toggle under **General** in Settings (shown on platforms with system tray support, i.e., Windows), localized across all 7 languages (`de`, `en`, `es`, `fr`, `it`, `nl`, `pt-BR`).
  - Preserved docked panel folding when the edge bar is active.

### Before / After Detail Comparisons

#### Settings → General: Keep in Taskbar on Close
Disabled by default so clicking the window close button exits echo cleanly unless the user opts in.

| Before | After |
| :---: | :---: |
| ![General settings before adding the close-to-tray switch](docs/changelog/v0.4.4/settings-before.png) | ![General settings with Keep in taskbar when closing disabled by default](docs/changelog/v0.4.4/settings-after.png) |

## v0.4.3 — 2026-12-19

Refines list padding and UI layout consistency across desktop and mobile, and moves the live voice activation level meter with a threshold marker into Settings.

### Summary of Changes

- **Voice Activation Meter Moved to Settings**
  - Removed the voice activation level bar from beneath the sidebar action buttons for a calmer main view on desktop and mobile.
  - Added a live microphone level bar with an aligned activation threshold marker directly beneath the **Voice activation threshold** slider in Settings.
- **Consistent List & Layout Primitives (Desktop & Mobile)**
  - Introduced shared `layout::list_view` and `layout::list_row` helpers so every scrollable list (file browser, channel tree, connect favorites, emoji manager, emoji picker, thread drawer, welcome favorites, narrow settings) keeps consistent top and bottom padding; fixed the top folder row touching the header divider in the mobile file browser and pinned the desktop file table header.
  - Unified header/footer bars (`header_bar`, `footer_bar`), cards (`card`), section headers (`section_header`), empty/loading states (`empty_state`, `loading_state`), and narrow dialog scrolling (`dialog_scroll`) across the client UI.
  - Extracted a shared `image_grid` module for 2×2 image galleries in Chat and Timeline with consistent `+N` overflow counts, and deduplicated attachment chip bars in Timeline and Thread composers.

### Before / After Detail Comparisons

#### Settings: Live Voice Level Meter & Threshold Marker
The microphone level meter now lives directly underneath the voice activation threshold slider with a vertical marker aligned to the configured dB threshold.

| Before | After |
| :---: | :---: |
| ![Voice activation slider without live meter in Settings](docs/changelog/v0.4.3/settings-meter-before.png) | ![Voice activation slider with live level bar and aligned threshold marker](docs/changelog/v0.4.3/settings-meter-after.png) |

#### Desktop Sidebar: Calmer Action Bar
Removing the inline voice level bar from beneath the sidebar action buttons keeps the main channel view calm and focused.

| Before | After |
| :---: | :---: |
| ![Desktop sidebar with voice level meter beneath action buttons](docs/changelog/v0.4.3/sidebar-desktop-before.png) | ![Calmer desktop sidebar without inline voice level meter](docs/changelog/v0.4.3/sidebar-desktop-after.png) |

#### Mobile View: File Browser List Padding & Action Bar
Top folder rows no longer touch the header divider in the mobile file browser thanks to `layout::list_view` and `layout::list_row`, alongside the cleaner action bar above.

| Before | After |
| :---: | :---: |
| ![Mobile file browser with top folder touching header divider and inline level bar](docs/changelog/v0.4.3/mobile-files-before.png) | ![Mobile file browser with consistent list padding and cleaner action bar](docs/changelog/v0.4.3/mobile-files-after.png) |

## v0.4.2 — 2026-12-19

Adds local preview and stop controls for your own shared desktop stream inside the Cinema tab, and prepares SignPath Foundation code signing for Windows releases.

### Summary of Changes

- **Preview & Stop Your Own Desktop Stream in Cinema**
  - Clicking your own shared screen card in the Cinema gallery (or starting a screen share from **Start stream**) now opens a live local preview on the Cinema stage and supports pop-out and OS fullscreen.
  - Restored explicit **Stop** controls for screen sharing in the own-screen stage header, pop-out window, on own stream cards in the gallery, and in the **Start stream** dropdown menu; **Overview** hides the local preview without interrupting the live share for others.
  - Lighting up the Cinema tab live indicator dot immediately when sharing your screen.
- **SignPath Foundation Code Signing Preparation**
  - Added `CODE_SIGNING_POLICY.md`, `.signpath/artifact-configuration.xml` (Deep Signing for `.msi` and `.exe`), and optional SignPath signing support in `.github/workflows/release.yml`.

### Before / After Detail Comparisons

#### Cinema Gallery: Stop & Open Your Own Screen Stream
Your own shared desktop card now provides a direct **Stop** button and opens a live local preview on click.

| Before | After |
| :---: | :---: |
| ![Cinema gallery own stream card without stop control](docs/changelog/v0.4.2/gallery-before.png) | ![Cinema gallery own stream card with stop button and preview click](docs/changelog/v0.4.2/gallery-after.png) |

#### Local Preview Stage for Your Own Desktop Stream
Opening your own shared screen inside Cinema shows a live local preview with **Overview**, **Pop out**, **Fullscreen**, and **Stop** controls:

![Own shared desktop stream preview on the Cinema stage](docs/changelog/v0.4.2/own-stage-after.png)

## v0.4.1 — 2026-12-19

Unifies the reaction bar and emoji picker across Chat, Timeline, and Thread views, enables multiline chat messages with automatic line wrapping and `Shift+Enter` line breaks, and streamlines the sidebar and narrow/mobile navigation into a single icon tab bar.

### Summary of Changes

- **Unified Reaction Widget (`Chat`, `Timeline`, and `Thread`)**
  - Extracted reaction pills, the `🙂` popover trigger, and server custom-emoji syncing into a single shared `ui::reactions` component used across chat messages, timeline posts, and thread comments.
  - Fixed custom server emojis missing from the Timeline and Thread emoji pickers (`TimelineUi` and `ThreadPane` now stay synced with `EmojiPicker::set_custom`).
  - Fixed comment reaction counters inheriting muted metadata text color so pills render with crisp foreground contrast everywhere.
- **Multiline Chat Input & Line Breaks**
  - Replaced the single-line chat input with an auto-growing, soft-wrapping `Textarea` (`1–6` rows) with `submit_on_enter(true)`: `Enter` sends immediately, `Shift+Enter` inserts a newline, and long messages wrap smoothly while keeping the footer bar aligned with `self_bar` at a single line.
  - Normalized `\r\n` / `\r` line endings on send and render so pasted multiline text and multi-line links preserve line breaks and paragraphs.
- **Sidebar & Mobile Layout Polish**
  - Consolidated the stacked narrow/mobile tab bars (`Channels | Chat` above a separate app bar) into **one** horizontal icon tab bar (`#` Channels, Timeline, Chat, Files, Cinema with live dot).
  - Moved the voice activation level meter (without label, with clean vertical padding) directly beneath the sidebar action buttons, and dropped the redundant online transmit-mode subtitle beneath the username in `self_bar` (keeping Away and Offline indicators).
  - Removed `justify_between` stretching and the redundant screen-share button from the sidebar action bar (screen sharing lives in the Stream/Cinema menu).
  - Increased narrow server/channel header height from `52 px` to `56 px` with explicit vertical padding so the server avatar and name have comfortable breathing room in mobile view.

### Before / After Detail Comparisons

#### Mobile Header, Action Bar, Voice Meter & Unified Icon Tab Bar
More vertical padding in the server header, compact left-aligned action controls with the label-less voice meter directly underneath, and **one** unified icon tab bar replacing two stacked bars.

| Before | After |
| :---: | :---: |
| ![Old mobile top chrome with stacked tabs](docs/changelog/ui-polish-v2/mobile-top-before.png) | ![Unified mobile icon tab bar and voice meter under actions](docs/changelog/ui-polish-v2/mobile-top-after.png) |

Switching to the `#` tab in the unified mobile bar opens the channel tree directly:

<img src="docs/changelog/ui-polish-v2/mobile-channels-after.png" alt="Mobile channels view with unified icon tab bar" width="320">

#### Desktop Sidebar Action Bar & Voice Level Meter
Left-aligned action buttons without `justify_between` or the duplicate screen-share button, with the voice activation level meter seated cleanly underneath.

| Before | After |
| :---: | :---: |
| ![Old desktop action bar stretched across sidebar](docs/changelog/ui-polish-v2/desktop-sidebar-before.png) | ![Compact desktop action bar with voice meter underneath](docs/changelog/ui-polish-v2/desktop-sidebar-after.png) |

#### Self Bar & Multiline Chat Input Footer
Username stays cleanly centered in `self_bar` below the tree (without the redundant online transmit-mode subtitle), aligned with the new multiline `Textarea` chat input bar.

| Before | After |
| :---: | :---: |
| ![Old self bar with level meter at bottom](docs/changelog/ui-polish-v2/desktop-bottom-before.png) | ![Clean self bar aligned with multiline chat input](docs/changelog/ui-polish-v2/desktop-bottom-after.png) |

#### Unified Comment Reactions
Comment reaction pills now share the exact same widget and foreground contrast as chat and post reactions, with server custom emojis available in the picker:

![Unified comment reactions in the thread drawer](docs/changelog/ui-polish-v2/thread-reactions-after.png)

## v0.4.0 — 2026-12-19

Introduces **Deep Channels** for organizing sub-communities inside a single echo server without cluttering the main channel tree. Server and clients must be updated together, because the wire version changes from `31` to `32`.

### Feature Introduction

Large servers often host distinct sub-communities (raid teams, game squads, project groups) that each need their own room hierarchy. Previously, every subchannel lived inside one shared tree, making the sidebar tall and noisy for everyone else.

Marking a permanent channel as a **Deep Channel** turns it into a self-contained space:

- **At-a-glance presence from the outside:** In the parent tree, a Deep Channel collapses to a single row with a grid icon and right chevron. Next to its name, **all** members anywhere inside its subtree appear as horizontally stacked avatars (up to 5 avatars plus a `+N` counter when more people are inside), along with a live stream indicator if anyone in the sub-community is streaming.
- **Rerooted tree perspective upon joining:** Double-clicking a Deep Channel joins it (voice & chat) and switches the sidebar tree so the Deep Channel becomes the new **root**. Its direct members appear at the top, followed by its subchannels starting cleanly at depth `0`.
- **Non-destructive back navigation & nesting:** A dedicated root header sits above the tree with a **Back** button (returning the sidebar to the parent perspective without leaving voice), a `+` button to create subchannels directly inside the Deep Channel, and breadcrumb trails for arbitrarily nested Deep Channels.

| Main Tree (Outside View) | Inside a Deep Channel (Rerooted View) |
| :---: | :---: |
| ![Deep Channel collapsed in the main tree with stacked avatars](docs/changelog/deep-channels/outer.png) | ![Inside a Deep Channel with root header, direct members, and subchannels](docs/changelog/deep-channels/inside.png) |

Admins and server owners can enable or toggle Deep Channel mode on any permanent channel when creating or editing it:

![Edit channel dialog showing the Deep Channel switch](docs/changelog/deep-channels/dialog.png)

### Before / After Detail Comparisons

#### Main Server Tree: Flat Subchannels vs. Collapsed Deep Channel Row
Instead of expanding every subchannel and member of a sub-community into the shared server tree, a Deep Channel stays a single compact row displaying all subtree members as horizontally stacked avatars (first 5 + `+N` counter).

| Before | After |
| :---: | :---: |
| ![Expanded Raids subchannels in the main tree](docs/changelog/deep-channels/tree-before.png) | ![Collapsed Raids Deep Channel with stacked avatars and +1 counter](docs/changelog/deep-channels/tree-after.png) |

#### Inside a Sub-Community: Shared Tree vs. Rerooted Perspective
Once joined, the sidebar focuses exclusively on the sub-community: a root header (`< Raids +`) anchors the view, direct members sit at the top, subchannels start at depth `0`, and nested Deep Channels (`Naxxramas 10`) show their own avatar stacks.

| Before | After |
| :---: | :---: |
| ![Indented subchannel inside the full server tree](docs/changelog/deep-channels/perspective-before.png) | ![Rerooted Deep Channel tree with root header and nested Deep Channel](docs/changelog/deep-channels/perspective-after.png) |

### Summary of Changes

- **Deep Channel UI & Navigation**
  - Added `Row::DeepChannel` with a horizontal stacked avatar strip (`DEEP_AVATAR_MAX = 5`) and `+N` overflow counter across the entire channel subtree (including nested Deep Channels).
  - Added `TreeState` root-perspective tracking (`root`, `enter_deep`, `leave_deep`, `sync`) that automatically enters a Deep Channel on join, preserves manual back-navigation without disconnecting voice, re-enters on double-clicking the already-joined Deep Channel, and falls back gracefully if the channel is deleted or unflagged.
  - Added the Deep Channel root header (`ChevronLeft` back button with parent tooltip, nested breadcrumb trail, double-click to rejoin the root voice room, `+` quick-create subchannel button, and full channel context menu).
  - Added the Deep Channel toggle to the Create/Edit Channel dialog (automatically pairing with permanent channels) and localized all new strings across all 7 languages (`de`, `en`, `es`, `fr`, `it`, `nl`, `pt-BR`).
  - Added `--view deep` and `--view deep-innen` screenshot scenes for `--shot`.
- **Protocol, Server & Storage**
  - Added `is_deep: bool` to `ChannelDto`, `CreateChannel`, and `EditChannel`, added `Rights::may_set_deep_channel` (Admin/Owner on permanent channels, excluding spacers), and raised `Wire::VERSION` from `31` to `32`.
  - Added the `is_deep INTEGER NOT NULL DEFAULT 0` column to the `channels` table in `server.sqlar` with an automatic forward migration (`PRAGMA table_info` + `ALTER TABLE`) for existing archives.
  - Documented in `CLAUDE.md`, `docs/techstack.md`, and `README.md` that schema compatibility with the legacy .NET/C# server is no longer a goal.

## v0.3.3 — 2026-12-17

Cinema usability release: adds true OS borderless fullscreen with auto-hiding controls and a detachable pop-out video window for multi-monitor setups. Compatible with `v0.3.0`–`v0.3.2` (wire version stays at 31).

### Features

- **True OS Fullscreen for Cinema & Shared Screens**
  - Replaced the in-window overlay with native GPUI OS fullscreen (`window.toggle_fullscreen()`), filling the entire monitor edge-to-edge while cleanly restoring window style and bounds on exit (`Esc`, `F`, double-click, button, or leaving/stopping the stream).
  - Added auto-hiding translucent overlay top and transport bars in fullscreen (hidden after 2.5 s of pointer inactivity while playing; always visible when paused or hovered) with automatic keyboard focus (`Space`, `←`/`→`, `M`, `↑`/`↓`, `F`, `Esc`).
- **Detachable Pop-Out Video Window**
  - Added a pop-out button next to the fullscreen button for both movies and shared screens to open the active stream in its own independent GPUI window with its own GPU texture atlas, transport/audio-track/quality controls, and independent OS fullscreen (ideal for a second monitor while keeping chat, timeline, and channels open).
  - Closing the pop-out window or clicking „Return to main window“ seamlessly docks playback back into the main window without interrupting the stream; stopping, leaving, or closing the app cleans up the pop-out automatically.
  - Localized all new pop-out and dock-back labels across all 7 languages (`de`, `en`, `es`, `fr`, `it`, `nl`, `pt-BR`).

## v0.3.2 — 2026-12-17

Multicore performance release for the cinema: scales H.264 encoding, closed-GOP decoding, H.265 plane scaling, and YUV-to-BGRA conversion across CPU cores with zero added startup or seek latency. Compatible with `v0.3.0` and `v0.3.1` (wire version stays at 31).

### Performance

- **Streaming GOP-Parallel Cinema Transcoding**
  - Replaced single-threaded host H.264 encoding with a streaming GOP-parallel pool (up to 4 `VideoEncoder` workers) where frame 0 streams out immediately while subsequent ~1 s IDR GOPs encode in parallel, raising 1080p H.265 throughput above 3× realtime.
  - Added a closed-GOP-parallel video decoder pool (up to 3 `CinemaVideoDecoder` workers) that splits strictly on closed IDR frames (H.264 NAL 5, H.265 NAL 19/20) so open-GOP HEVC CRA streams never lose RASL frames.
- **Parallel Plane Scaling & Color Conversion**
  - Added a fast 1:1 crop path (no fixed-point resampling when source and target sizes match) and parallel luma/chroma scaling for H.265 frames.
  - Parallelized `i420_to_bgra` across 4 horizontal strips, speeding up both host preview and viewer playback.

## v0.3.1 — 2026-12-17

Bug-fix and performance release for the cinema: smooth multi-threaded 1080p H.265 playback from network shares, glitch-free audio sync, reliable MKV seeking, and multichannel AAC support. Compatible with `v0.3.0` (wire version stays at 31).

### Performance & Playback

- **Multi-Threaded Cinema Host Pipeline**
  - Split host transcoding into four bounded stages (`echo-cinema-demux`, `echo-cinema-vdec`, `echo-cinema-venc`, and `echo-cinema-host`) so 1080p H.265 transcoding exceeds realtime instead of saturating a single core and stalling on refill bursts.
  - Increased MKV and MP4 file read buffers from 8 KiB to 4 MiB, removing SMB/NAS round-trip stalls.
  - Optimized `i420_to_bgra` conversion with 2-pixel chunked processing.
- **Smooth Lip-Sync Audio Clock**
  - Made `CinemaPictureClock::now()` advance continuously between video frames so `MusicMixer` no longer drops every second 20 ms audio frame on 24 fps movies.

### Bug Fixes

- **MKV Seeking with `CueRelativePosition`**
  - Replaced `matroska-demuxer`'s seek path with a dedicated `MkvStream` cluster/Cues reader that jumps cleanly to cluster boundaries and resumes on video keyframes, eliminating `invalid ebml data size` / `integers can be at most 8 bytes` seek errors while skipping inactive tracks without allocation.
- **Multichannel & HE-AAC Audio**
  - Replaced `symphonia-codec-aac` (which rejected streams with more than 2 channels) with pure-Rust `rusty_aac` 2.3, enabling 5.1/7.1 AAC and HE-AAC v1/v2 audio tracks in the cinema.

## v0.3.0 — 2026-12-16

Introduces the cinema: watch movies and shared screens together with everyone in the channel, transcoded and played back in pure Rust. Server and clients must be updated together, because the wire version changes from 30 to 31.

This release replaces `v0.2.0`, which was tagged without a version bump (its Windows builds still carry version 0.1.3) and shipped without the Linux server, and `v0.2.1`, which was never published.

### Screenshots

| Overview | Movie |
| --- | --- |
| ![All streams of a channel](docs/changelog/cinema/overview.png) | ![Watching a movie together](docs/changelog/cinema/movie.png) |

| Shared screen | Starting a stream |
| --- | --- |
| ![Watching a shared screen](docs/changelog/cinema/screen.png) | ![Empty cinema with the start button](docs/changelog/cinema/start.png) |

In a narrow window the cards use the full width:

![Overview in a narrow window](docs/changelog/cinema/overview-narrow.png)

### Features

- **Cinema Tab with Several Streams**
  - Several people can stream into a channel at once. All movies and shared screens appear side by side as cards; a click starts watching.
  - Added a "Start stream" menu that offers a movie file, the screens and the windows in one place. The separate screen tab is gone.
  - Hosts can watch another stream while their own movie keeps running for everyone else.
  - The channel header opens a single stream directly and leads to the overview when there are several.
  - Shared screens can now be watched in fullscreen.
- **Watch Movies Together**
  - The host opens a local MKV/WebM or MP4/M4V/MOV file and streams it to the channel.
  - Anyone in the channel can play, pause, seek and switch audio tracks; the server forwards the action to the host together with the name of who triggered it.
- **Pure-Rust Media Pipeline**
  - Decodes H.264 and H.265 video, including 10-bit HDR10 with tone mapping, and re-encodes it to uniform H.264.
  - Decodes AC-3, E-AC-3, DTS (core), AAC, FLAC, MP3, Opus, Vorbis, ALAC and PCM sound, downmixes 5.1/7.1 to stereo and sends 48 kHz Opus.
- **Smooth, Lip-Synced Playback**
  - Viewers use an adaptive 400–1200 ms jitter buffer with rebuffering, and the sound follows the picture clock.

### Protocol

- Added `CinemaState`, `CinemaControl` and `CinemaControlEvent`, and raised the wire version to `31`. Clients up to v0.1.3 cannot connect to a v0.3.0 server, and vice versa.

### Dependencies

- Added `rusty_h265`, `matroska-demuxer`, `mp4`, `symphonia` and `rubato` for the cinema pipeline.

## v0.1.3 — 2026-12-16

Maintenance release bringing all Cargo dependencies and GitHub Actions workflows up to date, migrating the pure-Rust TLS/QUIC crypto stack and Windows audio/window integrations to the latest major crate versions.

### Dependencies & Maintenance

- **RustCrypto & Randomness Stack Upgrades**
  - Upgraded `aes` (`0.8` → `0.9`), `aes-gcm` (`0.10` → `0.11`), `hkdf` (`0.12` → `0.13`), `hmac` (`0.12` → `0.13`), `sha2` (`0.10` → `0.11`), `p256` (`0.13` → `0.14`), `x25519-dalek` (`2` → `3`), `x509-cert` (`0.2` → `0.3`), and `getrandom` (`0.2` → `0.4`).
  - Removed legacy `rand_core 0.6` by switching `p256` and `x25519-dalek` to their native `getrandom` features and migrating all crypto call sites to `aead 0.6` (`AeadInOut`), `cipher 0.5` (`BlockCipherEncrypt`), `x509-cert 0.3` (`BuilderProfile`), and `getrandom::fill`.
  - Resolved `RUSTSEC-2026-0387` (`crypto-bigint 0.5` via `p256 0.13`) and `RUSTSEC-2026-0620` (`curve25519-dalek 4`) and removed both exceptions from `deny.toml`.
- **Windows Audio & System Crates**
  - Upgraded `wasapi` (`0.26` → `0.28`) and `windows` (`0.62` → `0.101`), adding the explicit `Win32_System_LibraryLoader` feature and migrating WASAPI client initialization and COM teardown (`deinitialize`) accordingly.
- **Core Runtime & Codec Updates**
  - Upgraded `base64` (`0.22` → `0.23`), `parking_lot` (`0.12` → `0.13`), `rusty-opus` (`1.0.2` → `1.2.1`), `turso_core` (`0.8.3` → `0.8.4`), `tokio` (`1.53.3` → `1.54.2`), `rustls` (`0.23.46` → `0.23.49`), `postcard` (`1.1.3` → `1.2.0`), `clap` (`4.6.7` → `4.6.10`), `bytes`, `anyhow`, `arc-swap`, `socket2`, and `rtrb`.
- **CI & Release Workflows**
  - Upgraded `actions/checkout` and `actions/upload-artifact` from `v4` to `v7` across `.github/workflows/ci.yml` and `.github/workflows/release.yml`.

## v0.1.2 — 2026-12-16

Bug-fix release addressing animated GIF playback in chat and custom emojis, fullscreen image viewer sizing across window aspect ratios, inline image previews, and the Social thread drawer alignment.

### Bug Fixes

- **Animated GIFs in Chat, Lightbox & Custom Emojis**
  - Attached stable GPUI element IDs to single chat images, chat gallery tiles, fullscreen viewer images, chat/post/comment reaction emojis, and custom emoji picker/dialog previews so GPUI advances animation frames instead of freezing on frame 0.
  - Updated `echo-core`'s image loader (`already_shown`) to check `is_gif` before serving a cached `.klein.png` thumbnail so GIFs always retain animation even if a stale thumbnail exists on disk.
- **Fullscreen Gallery Viewer Sizing & Layering**
  - Calculated fullscreen stage dimensions directly from `window.viewport_size()` with header-only image dimension detection and symmetric `24 px` vertical margins, preventing bottom clipping on 1920×1080, ultrawide, and portrait images.
  - Constrained `img(...)` via `.absolute().inset_0().size_full()` inside an `overflow_hidden()` frame sized to the exact fitted image bounds so clicks outside the image reliably close the viewer.
  - Rendered `ImageViewer` in a deferred layer above `Root` sheets so opening an image from inside the Social thread drawer appears on top of the drawer.
- **Proportional Image Previews & Responsive 2-Column Grids**
  - Scaled single images in Social posts and comments proportionally within dedicated post/comment bounds without upscaling small images or adding empty letterboxing bars, and fixed aspect-ratio overflow in narrow panes.
  - Replaced wrapping fixed/percentage tile layouts in Chat and Social multi-image galleries with true responsive 2-column rows (`flex_1` + spacer) and `absolute().inset_0()` cover images.
- **Social Comment Drawer Alignment**
  - Set `theme.sheet.margin_top = px(0.0)` in `palette::install` (echo uses the native OS title bar rather than gpui-kit's in-window `TitleBar`), removing the `34 px` gap at the top of the Social thread drawer.
  - Computed thread drawer width dynamically from `window.viewport_size().width` and fixed vertical padding/scrolling in `ThreadPane`.

## v0.1.1 — 2026-12-16

UI/UX and layout polish across the desktop client, moving screen sharing into its own dedicated **Screen** view in the app rail and tightening spacing, borders, and button sizes across every view and dialog. Also includes an English `README.md`.

### Layout Architecture & Dedicated Screen-Sharing App

A layout-focused refinement replacing the sticky screen-sharing split with a dedicated **Screen** app in the vertical/horizontal app rail, while improving spatial grouping, vertical economy in narrow windows, reading measure, and empty-state hierarchy across the client.

### Summary of Changes

- **Dedicated Screen App in the App Rail (No More Sticky Split)**
  - Added `Feature::Screen` (`IconName::Monitor`) as the 4th entry in the vertical/horizontal app bar across all seven locales (`de`, `en`, `es`, `fr`, `it`, `nl`, `pt-BR`).
  - Removed the sticky `60%` screen-sharing overlay (`STAGE_SHARE`) that previously sat pinned above Chat, Timeline, and Files—every app now owns 100% of the viewport below the channel header.
  - Added a green live indicator dot (`8 px`) on the Screen app-bar button whenever a screen share is active in the channel.
  - Clicking a live stream button in the channel header now starts watching and jumps directly into the full-canvas **Screen** view; while the Screen app is active, the duplicate stream button is hidden from the channel header.
  - Added a dedicated `44 px` stage control bar (live dot, sharer name, multi-stream switcher pills, and an outlined `Stop watching` button), a centered stream lobby when streams are live but not yet selected, and a matching empty state when nobody is sharing.

- **Channel Header Grouping & Presence Pill**
  - Grouped channel members into a compact overlapping avatar stack inside a bordered presence pill (`●●●● 4`) instead of loose floating circles.
  - Added a `20 px` vertical hairline divider separating channel context (live stream trigger & presence pill) from app-specific actions (`New Folder`, `Upload …`).
  - In narrow windows, hid the presence pill whenever a stream button or file action is present so the channel title stays untruncated.

- **Narrow Window Vertical Economy**
  - Compacted both the server header and channel header from `64 px` to `52 px` in narrow windows (`BAR_HEADER_NARROW_H`), reclaiming `24 px` of vertical content space.
  - Unified the narrow `Channels | Chat` tab bar background with the sidebar surface (`cx.theme().sidebar`) to eliminate the contrasting dark stripe between adjacent bars.

- **Readable Chat Measure, Editorial Timeline & Structured Settings**
  - Capped chat text bubbles to a comfortable `760 px` maximum reading width (`BUBBLE_MAX_W`) so lines stay scannable on wide monitors.
  - Extended the timeline filter row with a full-width hairline divider rule separating the composer from the post feed, and placed post channel tags underneath the author's name so long names stay readable in both the timeline and the thread drawer.
  - Added a vertical column divider between `Audio` and `General` in Settings, separated notification sound toggles from appearance radios with a top border, and placed the live-preview note inside a bordered muted callout box.
  - Added a shared `48 px` rounded icon badge (`empty_badge`) to empty states in Files and Screen for a consistent visual anchor.

---

### Before / After Detail Comparisons (Layout)

#### Dedicated Screen App vs. Sticky Split
Screen sharing moves out of the sticky 60% split above Chat into its own full-canvas **Screen** view in the vertical app rail (with a green live indicator dot) and a dedicated stage toolbar.

| Before | After |
| :---: | :---: |
| ![Sticky screen share before](docs/changelog/layout-polish/screen-app-before.png) | ![Dedicated screen app after](docs/changelog/layout-polish/screen-app-after.png) |

#### Channel Header Grouping & Presence Pill
Overlapping member avatars inside a bordered presence pill, separated from file actions by a vertical hairline divider.

| Before | After |
| :---: | :---: |
| ![Channel header before](docs/changelog/layout-polish/header-grouping-before.png) | ![Channel header after](docs/changelog/layout-polish/header-grouping-after.png) |

#### Narrow Window Chrome & 4-App Bar
Compact `52 px` headers (+24 px content space), unified tab-bar surface, 4th Screen icon with live dot, and an untruncated channel name.

| Before | After |
| :---: | :---: |
| ![Narrow layout before](docs/changelog/layout-polish/narrow-layout-before.png) | ![Narrow layout after](docs/changelog/layout-polish/narrow-layout-after.png) |

#### Settings Column Divider & Grouping
Vertical column divider between `Audio` and `General`, horizontal separator above notification toggles, and a bordered callout box for the live-preview note.

| Before | After |
| :---: | :---: |
| ![Settings layout before](docs/changelog/layout-polish/settings-layout-before.png) | ![Settings layout after](docs/changelog/layout-polish/settings-layout-after.png) |

#### Timeline Feed Separator & Post Tags
Hairline rule extending from the channel filter cleanly separates the composer from the feed, and post channel tags sit directly beneath the author's name.

| Before | After |
| :---: | :---: |
| ![Timeline feed before](docs/changelog/layout-polish/timeline-feed-before.png) | ![Timeline feed after](docs/changelog/layout-polish/timeline-feed-after.png) |

#### Empty State Icon Badge
Shared `48 px` icon badge anchors the empty-folder state (and the empty Screen view).

| Before | After |
| :---: | :---: |
| ![Empty state before](docs/changelog/layout-polish/empty-state-before.png) | ![Empty state after](docs/changelog/layout-polish/empty-state-after.png) |

#### Chat Reading Measure & App Rail Live Dot
4-item app rail with live green indicator dot, presence pill in the channel header, and capped `760 px` chat bubble measure.

| Before | After |
| :---: | :---: |
| ![Chat layout before](docs/changelog/layout-polish/chat-measure-before.png) | ![Chat layout after](docs/changelog/layout-polish/chat-measure-after.png) |

---

### UI/UX Polish: Spacing, Borders & Button Sizes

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
