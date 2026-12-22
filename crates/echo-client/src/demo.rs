//! Ein erfundener Server fuer `--shot` (wie `DemoData.cs`): ohne Netz und
//! Audio zeigen Baum, Chat und Leisten trotzdem Inhalt. [`DemoLink`] steht
//! fuer die Session und tut bei Aktionen nichts.

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use echo_core::{
    ChannelInfo, ChatArchive, ChatImage, ChatImageCache, ChatImageLoader, ChatLine, ClientInfo,
    ConnectionState, EventKind, FileListing, LINK_SAMPLES, LinkSample, Profile, ProfilePost,
    Reaction, ServerSnapshot, StreamInfo, SystemKind, VpnMember,
};
use echo_protocol::{FileEntryDto, Role, StreamKind};
use echo_storage::Favorite;
use time::macros::time;
use time::{OffsetDateTime, Time};

use crate::link::{Action, Link};
use crate::link_quality::HISTORY;
use crate::screen::{
    DecodedPicture, LoopbackTarget, RenderImage, Screen, ScreenChoice, ScreenSource,
    into_render_image,
};
use crate::settings::Settings;
use crate::voice::{AudioDevice, Cue, Direction, Voice};

/// Antwortzeit, die der Kopf der Seitenleiste zeigt.
const ROUND_TRIP: Duration = Duration::from_millis(24);
/// So lange steht die erfundene Verbindung schon.
const CONNECTED_FOR: Duration = Duration::from_mins(72);
/// Wann der Abend im Verlauf beginnt (Ortszeit).
const EVENING: Time = time!(20:14);

/// Eine Minute Leitung: ruhiger Ping mit einer Spitze, zweimal selbst
/// gesprochen und wenig Verlust.
fn link_samples() -> Vec<LinkSample> {
    /// Abweichung vom Ping in ms, im Kreis.
    const WOBBLE: [u64; 8] = [0, 2, 1, 4, 3, 1, 5, 2];
    /// Sekunde und Ping der Spitze.
    const SPIKE: [(u64, u64); 4] = [(37, 41), (38, 92), (39, 57), (40, 31)];
    const PACKETS: u64 = 25;
    let start = CONNECTED_FOR.saturating_sub(HISTORY);
    let mut sample = LinkSample {
        min_ping: Duration::from_millis(19),
        sent_packets: 5_482,
        lost_packets: 9,
        sent_bytes: 6_600_000,
        received_bytes: 77_300_000,
        mtu: 1_452,
        ..LinkSample::default()
    };
    (0..LINK_SAMPLES as u64)
        .map(|second| {
            let wobble = WOBBLE[usize::from((second % 8) as u8)];
            let ping = SPIKE
                .iter()
                .find(|(at, _)| *at == second)
                .map_or(21 + wobble, |(_, ping)| *ping);
            let speaking = (10..24).contains(&second) || (44..58).contains(&second);
            sample.at = start + Duration::from_secs(second);
            sample.ping = Duration::from_millis(ping);
            sample.sent_packets += PACKETS;
            sample.lost_packets += u64::from(matches!(second, 17 | 38 | 39 | 41));
            sample.sent_bytes += if speaking { 8_000 } else { 900 } + wobble * 90;
            sample.received_bytes += 17_000 + wobble * 900;
            sample
        })
        .collect()
}
const SECONDS_PER_DAY: u64 = 24 * 60 * 60;

fn channel(id: u64, parent: u64, order: u64, name: &str) -> ChannelInfo {
    ChannelInfo {
        id,
        parent,
        order,
        name: name.to_owned(),
        topic: None,
        has_password: false,
        is_default: id == 2,
        max_clients: -1,
        needed_talk_power: 0,
        permanent: true,
        is_deep: false,
        created_by: 0,
    }
}

/// Der Fingerabdruck einer erfundenen Person.
pub(crate) fn key(name: &str) -> String {
    format!("SHA256:demo-{}", name.to_lowercase())
}

fn client(id: u16, channel: u64, name: &str) -> ClientInfo {
    ClientInfo {
        id,
        channel,
        name: name.to_owned(),
        fingerprint: key(name),
        input_muted: false,
        output_muted: false,
        away_message: None,
        talk_power: 0,
        role: Role::Member,
        is_self: id == 1,
        vpn: Some(VpnMember {
            address: Ipv4Addr::new(10, 77, 0, id.to_be_bytes()[1]),
            active: false,
        }),
    }
}

/// Sylvanas, Anduin und Illidan sind im privaten Netz (echo-393).
const VPN_CLIENTS: [u16; 3] = [3, 5, 6];

/// Der Server "Azeroth Voice": zehn Kanaele mit Spacern und einem mit
/// Passwort, neun Leute; man selbst ist Thrall (Besitzer) im Raid.
#[must_use]
pub fn snapshot() -> ServerSnapshot {
    let mut icc = channel(5, 4, 0, "Eiskronenzitadelle 25");
    icc.max_clients = 25;
    icc.has_password = true;
    icc.topic = Some("Lichkönig heroisch · Treffen 20:30".into());
    let mut hall = channel(2, 0, 1, "Eingangshalle");
    hall.topic = Some("Bitte kurz warten".into());
    let mut naxx = channel(6, 4, 5, "Naxxramas 10");
    naxx.max_clients = 10;
    let mut arena = channel(8, 7, 0, "Arena 3v3");
    arena.max_clients = 3;
    let mut afk = channel(10, 0, 7, "AFK");
    afk.topic = Some("Abwesend".into());
    let channels = vec![
        channel(1, 0, 0, "[cspacer]Willkommen in Azeroth"),
        hall,
        channel(3, 0, 2, "[spacer1]"),
        channel(4, 0, 3, "Raids"),
        icc,
        naxx,
        channel(7, 0, 4, "PvP"),
        arena,
        channel(9, 7, 8, "Alteractal"),
        afk,
    ];
    let mut thrall = client(1, 5, "Thrall");
    thrall.role = Role::Owner;
    let mut sylvanas = client(3, 5, "Sylvanas");
    sylvanas.input_muted = true;
    let mut arthas = client(4, 5, "Arthas");
    arthas.output_muted = true;
    let mut uther = client(8, 10, "Uther");
    uther.away_message = Some("Essen".into());
    let mut clients = vec![
        thrall,
        client(2, 5, "Jaina"),
        sylvanas,
        arthas,
        client(5, 2, "Anduin"),
        client(6, 8, "Illidan"),
        client(7, 8, "Tyrande"),
        uther,
        client(9, 9, "Grom"),
    ];
    for client in &mut clients {
        let active = VPN_CLIENTS.contains(&client.id);
        client.vpn = client.vpn.map(|vpn| VpnMember { active, ..vpn });
    }
    ServerSnapshot {
        server_name: "Azeroth Voice".into(),
        welcome_message: "Willkommen!".into(),
        own_client_id: 1,
        own_role: Some(Role::Owner),
        channels,
        clients,
        // Jaina teilt ihren Systemton, damit das Schild zu sehen ist
        // (echo-62); Sylvanas ihren Bildschirm (echo-264).
        streams: vec![
            StreamInfo {
                id: 20,
                owner: 2,
                kind: StreamKind::Radio,
                title: "Spotify".into(),
            },
            StreamInfo {
                id: DEMO_SCREEN,
                owner: 3,
                kind: StreamKind::Screen,
                title: "Bildschirm".into(),
            },
        ],
        version: 1,
    }
}

/// Heute um 20:14 Ortszeit plus `minutes`; gestern mit negativem Tag.
fn evening(days_back: u64, minutes: u64) -> SystemTime {
    let now = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
    let start = now.replace_time(EVENING);
    let unix = u64::try_from(start.unix_timestamp()).unwrap_or(0);
    SystemTime::UNIX_EPOCH + Duration::from_secs(unix - days_back * SECONDS_PER_DAY + minutes * 60)
}

fn line(archive: ChatArchive, from: &str, text: &str, seq: i64, time: SystemTime) -> ChatLine {
    ChatLine {
        time,
        archive,
        from: from.to_owned(),
        author: key(from),
        text: text.to_owned(),
        own: from == "Thrall",
        peer_name: String::new(),
        kind: None,
        images: Vec::new(),
        videos: Vec::new(),
        seq,
        reactions: Vec::new(),
    }
}

fn system(kind: SystemKind, text: &str, time: SystemTime) -> ChatLine {
    ChatLine {
        time,
        ..ChatLine::system(kind, text)
    }
}

/// Der Verlauf: ein Eintrag von gestern, der Rest von heute, damit
/// Tagestrenner zu sehen sind (echo-109).
#[must_use]
pub fn history() -> Vec<ChatLine> {
    let raid = ChatArchive::channel(5);
    let mut whisper = line(
        ChatArchive::private("SHA256:demo-sylvanas"),
        "Sylvanas",
        "Kannst du mir nachher kurz beim Sortieren helfen?",
        1,
        evening(0, 4),
    );
    whisper.peer_name = "Sylvanas".into();
    vec![
        line(
            raid.clone(),
            "Arthas",
            "Logs vom Raid liegen unter https://logs.example.org/icc-25",
            1,
            evening(1, 147),
        ),
        system(
            SystemKind::Info,
            "Verbunden mit Azeroth Voice.",
            evening(0, 0),
        ),
        system(
            SystemKind::Join,
            "Sylvanas hat den Kanal betreten.",
            evening(0, 0),
        ),
        line(
            raid.clone(),
            "Jaina",
            "Alle da? Wir pullen in zwei Minuten.",
            2,
            evening(0, 1),
        ),
        line(
            raid.clone(),
            "Thrall",
            "Bereit. Buffs sind oben.",
            3,
            evening(0, 2),
        ),
        line(
            raid,
            "Anduin",
            "Ist noch ein Platz frei für Naxx?",
            4,
            evening(0, 3),
        ),
        whisper,
    ]
}

/// Minuten nach Beginn des Abends, hinter dem uebrigen Verlauf.
const PRIVATE_FROM: u64 = 10;

/// Der Privatchat von `--shot`.
#[must_use]
pub fn private_chat() -> Vec<ChatLine> {
    [
        (
            "Jaina",
            "Hast du heute Abend noch Platz im Raid? Uther fällt aus, wir bräuchten einen Heiler.",
        ),
        ("Thrall", "Ja, einer geht noch. Bring Flasks mit!"),
        ("Jaina", "Mach ich. Ich portale euch dann alle hin."),
        ("Jaina", "Um acht im Raid-Kanal?"),
        ("Thrall", "Perfekt, bis gleich."),
    ]
    .into_iter()
    .zip(1_u16..)
    .map(|((from, text), seq)| ChatLine {
        peer_name: "Jaina".into(),
        ..line(
            ChatArchive::private(&key("Jaina")),
            from,
            text,
            i64::from(seq),
            evening(0, PRIVATE_FROM + u64::from(seq)),
        )
    })
    .collect()
}

/// Kennung des Bildes im Verlauf von `--shot`.
const DEMO_IMAGE: &str = "d3e0";
/// Das Standbild des Hochkant-Videos.
const DEMO_UPRIGHT: &str = "d3e1";
const UPRIGHT: (u32, u32) = (360, 640);

/// Ein Video im Querformat, wie es am Raid-Chat haengt.
#[must_use]
pub fn video() -> echo_core::ChatVideo {
    echo_core::ChatVideo {
        file_id: "demo-video".into(),
        name: "raid-kill.mp4".into(),
        size: 48_300_000,
        width: 1920,
        height: 1080,
        duration_ms: 34_000,
        poster: Some(ChatImage {
            id: DEMO_IMAGE.into(),
            width: 1920,
            height: 1080,
            size: 0,
        }),
    }
}

/// Ein Video vom Telefon.
fn upright_video() -> echo_core::ChatVideo {
    echo_core::ChatVideo {
        file_id: "demo-hochkant".into(),
        name: "vom-telefon.mov".into(),
        width: UPRIGHT.0 * 3,
        height: UPRIGHT.1 * 3,
        duration_ms: 12_000,
        poster: Some(ChatImage {
            id: DEMO_UPRIGHT.into(),
            width: UPRIGHT.0,
            height: UPRIGHT.1,
            size: 0,
        }),
        ..video()
    }
}

fn animation() -> ChatImage {
    ChatImage {
        id: DEMO_GIF.into(),
        width: DEMO_GIF_W,
        height: DEMO_GIF_H,
        size: 1,
    }
}

/// Zwei Nachrichten mit Videos fuer `--view video`.
#[must_use]
pub fn video_lines() -> Vec<ChatLine> {
    let message = |from: &str, text: &str, seq, video| ChatLine {
        videos: vec![video],
        ..line(ChatArchive::channel(5), from, text, seq, evening(0, 10))
    };
    vec![
        message("Arthas", "Gestern vom Handy", 10, upright_video()),
        message("Jaina", "Der Kill als Video!", 11, video()),
    ]
}

/// Die Stelle, an der das Video der letzten Nachricht spielt.
#[must_use]
pub fn playing_clip() -> crate::clip::Clip {
    crate::clip::Clip {
        place: "chat-5-11-0".into(),
        video: video(),
    }
}

/// Die Posts mit Videos fuer `--view video-timeline`.
#[must_use]
pub fn video_posts() -> Vec<echo_core::timeline::Post> {
    use echo_core::timeline::{Comment, Post};
    let mut posts = posts();
    posts.truncate(2);
    if let Some(Post {
        images,
        comments,
        videos,
        text,
        ..
    }) = posts.first_mut()
    {
        *text = "Der Kill von gestern, zum Nachschauen:".into();
        images.clear();
        *videos = vec![video()];
        if let Some(Comment { images, videos, .. }) = comments.first_mut() {
            images.clear();
            *videos = vec![upright_video()];
        }
    }
    posts
}

/// Kennung des kleinen animierten GIFs in der Timeline (echo-292).
const DEMO_GIF: &str = "91f0";
const DEMO_GIF_W: u32 = 160;
const DEMO_GIF_H: u32 = 90;

/// Posts der Vorschau: ein kurzer mit langem Namen, einer mit vielen
/// Kommentaren, einer mit Bildern.
#[must_use]
pub fn posts() -> Vec<echo_core::timeline::Post> {
    use echo_core::timeline::{Comment, Post};
    let picture = ChatImage {
        id: DEMO_IMAGE.into(),
        width: 640,
        height: 360,
        size: 1,
    };
    let comment = |id, author: &str, text: &str, minutes| Comment {
        id,
        time: evening(0, minutes),
        author: author.into(),
        author_key: key(author),
        own: author == "Thrall",
        text: text.into(),
        images: Vec::new(),
        videos: Vec::new(),
        reactions: Vec::new(),
    };
    vec![
        Post {
            id: 3,
            time: evening(0, 50),
            author: "Großmagierin Jaina Prachtmeer von Theramore".into(),
            author_key: key("Jaina"),
            own: true,
            text: "Raid am Donnerstag um 20 Uhr.".into(),
            images: vec![animation()],
            videos: Vec::new(),
            reactions: Vec::new(),
            comments: vec![
                // Ein Kommentar mit GIF (echo-293).
                Comment {
                    images: vec![animation()],
                    ..comment(7, "Arthas", "Passt.", 51)
                },
                Comment {
                    reactions: vec![Reaction {
                        emoji: "👍".into(),
                        by: vec!["Jaina".into()],
                        mine: false,
                    }],
                    ..comment(8, "Thrall", "Bin da.", 52)
                },
            ],
            channel: 2,
            channel_name: "Raid".into(),
        },
        Post {
            id: 2,
            time: evening(0, 30),
            author: "Jaina".into(),
            author_key: key("Jaina"),
            own: false,
            text: "Lichkönig liegt! Danke an alle, war ein super Abend. Screenshots vom Kill:"
                .into(),
            images: vec![picture.clone(), picture.clone(), picture],
            videos: Vec::new(),
            reactions: vec![
                Reaction {
                    emoji: "🎉".into(),
                    by: vec!["Thrall".into(), "Arthas".into(), "Sylvanas".into()],
                    mine: true,
                },
                Reaction {
                    emoji: ":raid_ready:".into(),
                    by: vec!["Grom".into()],
                    mine: false,
                },
            ],
            comments: vec![
                comment(1, "Arthas", "Endlich!", 31),
                comment(2, "Sylvanas", "Nächste Woche heroisch?", 32),
                comment(3, "Grom", "Bin dabei.", 33),
                comment(4, "Thrall", "Ich mache den Kalender fertig.", 34),
                comment(5, "Jaina", "Perfekt, danke!", 35),
            ],
            channel: 2,
            channel_name: "Raid".into(),
        },
        Post {
            id: 1,
            time: evening(1, 10),
            author: "Thrall".into(),
            author_key: key("Thrall"),
            own: true,
            text: "Willkommen auf der neuen Timeline. Hier stehen Ankündigungen, Raidpläne und alles, was nicht im Chat untergehen soll."
                .into(),
            images: Vec::new(),
            videos: Vec::new(),
            reactions: Vec::new(),
            comments: vec![comment(6, "Anduin", "Sehr schön!", 12)],
            channel: 0,
            channel_name: String::new(),
        },
    ]
}

/// Eigene Emojis der Vorschau; das Bild ist das des Verlaufs.
#[must_use]
pub fn emojis() -> Vec<echo_core::CustomEmoji> {
    ["abendrot", "raid_ready"]
        .into_iter()
        .map(|name| echo_core::CustomEmoji {
            name: name.into(),
            image: ChatImage {
                id: DEMO_IMAGE.into(),
                width: 640,
                height: 360,
                size: 1,
            },
        })
        .collect()
}

/// So viele Posts mit je so vielen Fotos zeigt `--view timeline-fotos`.
const PHOTO_POSTS: u32 = 20;
const PHOTOS_PER_POST: u32 = 3;
/// Groesse eines Fotos wie aus einer Kamera oder einem Bildschirmfoto.
const PHOTO_W: u32 = 3000;
const PHOTO_H: u32 = 2000;

fn photo_id(n: u32) -> String {
    format!("f0{n:04x}")
}

/// Posts voller grosser Fotos: misst, was die Timeline an Speicher braucht
/// (echo-306). Jedes Foto ist ein eigenes, damit nichts geteilt wird.
#[must_use]
pub fn photo_posts() -> Vec<echo_core::timeline::Post> {
    (0..PHOTO_POSTS)
        .map(|p| echo_core::timeline::Post {
            id: i64::from(100 + p),
            time: evening(0, u64::from(p)),
            author: "Jaina".into(),
            author_key: key("Jaina"),
            own: false,
            text: format!("Fotos vom Abend, Teil {}", p + 1),
            images: (0..PHOTOS_PER_POST)
                .map(|i| ChatImage {
                    id: photo_id(p * PHOTOS_PER_POST + i),
                    width: PHOTO_W,
                    height: PHOTO_H,
                    size: 1,
                })
                .collect(),
            videos: Vec::new(),
            reactions: Vec::new(),
            comments: Vec::new(),
            channel: 0,
            channel_name: String::new(),
        })
        .collect()
}

/// Legt die Fotos von [`photo_posts`] in den Cache der Vorschau, soweit sie
/// fehlen.
pub fn write_photos() {
    let cache = ChatImageCache::new(std::env::temp_dir().join("echo-shot-bilder"));
    for n in 0..PHOTO_POSTS * PHOTOS_PER_POST {
        let Ok(path) = cache.path_of(&photo_id(n)) else {
            continue;
        };
        if !path.is_file() {
            write_photo(&path, n);
        }
        if !echo_core::thumbnail_path(&path).is_file() {
            let _ = echo_core::make_thumbnail(&path);
        }
    }
}

fn write_photo(path: &std::path::Path, n: u32) {
    let tint = u8::try_from(n * 4 % 256).unwrap_or(0);
    let photo = image::RgbImage::from_fn(PHOTO_W, PHOTO_H, |x, y| {
        let fade = |v: u32, max: u32| u8::try_from(v * 255 / max).unwrap_or(0);
        image::Rgb([fade(x, PHOTO_W), tint, fade(y, PHOTO_H)])
    });
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(path));
    let _ = photo.save_with_format(path, image::ImageFormat::Png);
}

/// Ein Lader, der das Bild des Verlaufs schon im Cache hat: ein Verlauf
/// von Abendrot zu Nacht, ohne Netz.
#[must_use]
pub fn images() -> Option<ChatImageLoader> {
    static RUNTIME: std::sync::OnceLock<Option<tokio::runtime::Runtime>> =
        std::sync::OnceLock::new();
    let runtime = RUNTIME
        .get_or_init(|| tokio::runtime::Builder::new_current_thread().build().ok())
        .as_ref()?;
    let cache = ChatImageCache::new(std::env::temp_dir().join("echo-shot-bilder"));
    let path = cache.path_of(DEMO_IMAGE).ok()?;
    std::fs::create_dir_all(path.parent()?).ok()?;
    write_sunset(&path, (640, 360)).ok()?;
    echo_core::make_thumbnail(&path).ok()?;
    write_pulse(&cache.path_of(DEMO_GIF).ok()?).ok()?;
    let upright = cache.path_of(DEMO_UPRIGHT).ok()?;
    write_sunset(&upright, UPRIGHT).ok()?;
    echo_core::make_thumbnail(&upright).ok()?;
    write_portraits(&cache)?;
    write_crest(&cache)?;
    Some(ChatImageLoader::new(
        cache,
        runtime.handle().clone(),
        |_, _, _| async { Err(echo_core::ImageFailure::Unavailable) },
    ))
}

fn write_portraits(cache: &ChatImageCache) -> Option<()> {
    for portrait in &PORTRAITS {
        let path = cache.path_of(portrait.image).ok()?;
        // Nur einmal: mehrere Aufnahmen zugleich teilen sich den Ordner.
        if !path.is_file() || !echo_core::thumbnail_path(&path).is_file() {
            std::fs::write(&path, portrait.jpeg).ok()?;
            echo_core::make_thumbnail(&path).ok()?;
        }
    }
    Some(())
}

/// Ein kleines GIF, dessen Farbe pulsiert: zeigt Originalgroesse und
/// Animation in der Timeline.
fn write_pulse(path: &std::path::Path) -> image::ImageResult<()> {
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, Frame, Rgba, RgbaImage};
    const FRAMES: u8 = 6;
    const FRAME_MS: u32 = 120;
    let mut encoder = GifEncoder::new(std::fs::File::create(path)?);
    encoder.set_repeat(Repeat::Infinite)?;
    for step in 0..FRAMES {
        let shade = 80 + step * 30;
        let buffer = RgbaImage::from_fn(DEMO_GIF_W, DEMO_GIF_H, |x, _| {
            let band = u8::try_from(x * 100 / DEMO_GIF_W).unwrap_or(0);
            Rgba([shade, 60 + band, 200 - shade / 2, 255])
        });
        encoder.encode_frame(Frame::from_parts(
            buffer,
            0,
            0,
            Delay::from_numer_denom_ms(FRAME_MS, 1),
        ))?;
    }
    Ok(())
}

fn write_sunset(path: &std::path::Path, (w, h): (u32, u32)) -> Result<(), png::EncodingError> {
    let file = std::fs::File::create(path)?;
    let mut encoder = png::Encoder::new(file, w, h);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header()?;
    let mut pixels = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        // 0..=255 ueber die Hoehe; passt immer in ein Byte.
        let t = u8::try_from(y * 255 / (h - 1)).unwrap_or(u8::MAX);
        for x in 0..w {
            let glow = u8::try_from(x * 60 / w).unwrap_or(0);
            pixels.extend_from_slice(&[
                255 - t / 2,
                140u8.saturating_sub(t / 2) + glow,
                60 + t / 2,
            ]);
        }
    }
    writer.write_image_data(&pixels)
}

/// Kennung und Kantenlaenge des Serverbilds.
const CREST: &str = "a0ff";
const CREST_SIDE: u32 = crate::avatar_picture::AVATAR_SIDE;

/// Das Bild des Demo-Servers.
#[must_use]
pub fn crest() -> ChatImage {
    ChatImage {
        id: CREST.into(),
        width: CREST_SIDE,
        height: CREST_SIDE,
        size: 1,
    }
}

/// Ein goldener Stern vor Nachtblau; gezeichnet, damit kein weiteres Bild
/// ins Programm muss.
fn write_crest(cache: &ChatImageCache) -> Option<()> {
    let path = cache.path_of(CREST).ok()?;
    if !path.is_file() || !echo_core::thumbnail_path(&path).is_file() {
        image::RgbImage::from_fn(CREST_SIDE, CREST_SIDE, crest_pixel)
            .save_with_format(&path, image::ImageFormat::Png)
            .ok()?;
        echo_core::make_thumbnail(&path).ok()?;
    }
    Some(())
}

fn crest_pixel(x: u32, y: u32) -> image::Rgb<u8> {
    // Astroide: die geschwungene Raute eines vierzackigen Sterns.
    const RADIUS: f64 = 0.72;
    const GOLD: image::Rgb<u8> = image::Rgb([236, 190, 92]);
    let half = f64::from(CREST_SIDE) / 2.0;
    let from_center = |v: u32| ((f64::from(v) + 0.5) / half - 1.0).abs() / RADIUS;
    if from_center(x).powf(2.0 / 3.0) + from_center(y).powf(2.0 / 3.0) < 1.0 {
        return GOLD;
    }
    let shade = u8::try_from(y * 60 / CREST_SIDE).unwrap_or(0);
    image::Rgb([22, 34 + shade / 2, 74 + shade])
}

/// Ein gemaltes Profilbild; die anderen Leute haben keins, damit auch der
/// Farbkreis zu sehen ist.
struct Portrait {
    name: &'static str,
    image: &'static str,
    jpeg: &'static [u8],
}

const PORTRAITS: [Portrait; 4] = [
    Portrait {
        name: "Thrall",
        image: "a001",
        jpeg: include_bytes!("../assets/profile/thrall.jpg"),
    },
    Portrait {
        name: "Jaina",
        image: "a002",
        jpeg: include_bytes!("../assets/profile/jaina.jpg"),
    },
    Portrait {
        name: "Sylvanas",
        image: "a003",
        jpeg: include_bytes!("../assets/profile/sylvanas.jpg"),
    },
    Portrait {
        name: "Arthas",
        image: "a004",
        jpeg: include_bytes!("../assets/profile/arthas.jpg"),
    },
];

impl Portrait {
    fn image(&self) -> ChatImage {
        ChatImage {
            id: self.image.into(),
            width: crate::avatar_picture::AVATAR_SIDE,
            height: crate::avatar_picture::AVATAR_SIDE,
            size: self.jpeg.len() as u64,
        }
    }
}

/// Wer ein Profilbild hat.
#[must_use]
pub fn avatars() -> Vec<(String, ChatImage)> {
    PORTRAITS.iter().map(|p| (key(p.name), p.image())).collect()
}

/// Das Profil einer erfundenen Person: Jaina und Thrall mit allem, Uther
/// ohne Bild und Farbe, Kael'thas ist offline.
#[must_use]
pub fn profile(fingerprint: &str) -> Option<Profile> {
    const DAY: Duration = Duration::from_hours(24);
    let ago = |time: Duration| SystemTime::now() - time;
    let (name, color, bio, online, member_for) = if fingerprint == key("Jaina") {
        (
            "Jaina",
            Some([31, 122, 128]),
            "Erzmagierin und Raidleitung. Meist ab 20 Uhr da, sonntags wird gekocht statt geraidet.",
            Some(Duration::from_hours(2)),
            DAY * 650,
        )
    } else if fingerprint == key("Thrall") {
        (
            "Thrall",
            Some([47, 98, 196]),
            "Schamane, Wächter der Elemente und der Gildenkasse.",
            Some(CONNECTED_FOR),
            DAY * 900,
        )
    } else if fingerprint == key("Kaelthas") {
        ("Kaelthas", None, "", None, DAY * 200)
    } else {
        let snapshot = snapshot();
        let known = snapshot
            .clients
            .iter()
            .find(|c| c.fingerprint == fingerprint)?;
        return Some(Profile {
            name: known.name.clone(),
            role: known.role,
            ..plain_profile(fingerprint, Some(ago(CONNECTED_FOR)))
        });
    };
    let posts = posts()
        .into_iter()
        .filter(|p| p.author_key == fingerprint)
        .map(|p| ProfilePost {
            id: p.id,
            time: p.time,
            text: p.text,
        })
        .collect();
    Some(Profile {
        name: name.into(),
        role: if name == "Thrall" {
            Role::Owner
        } else {
            Role::Member
        },
        color,
        bio: bio.into(),
        joined: Some(ago(member_for)),
        last_seen: ago(DAY * 2),
        posts,
        ..plain_profile(fingerprint, online.map(ago))
    })
}

fn plain_profile(fingerprint: &str, online_since: Option<SystemTime>) -> Profile {
    Profile {
        fingerprint: fingerprint.to_owned(),
        name: String::new(),
        role: Role::Member,
        avatar: PORTRAITS
            .iter()
            .find(|p| key(p.name) == fingerprint)
            .map(Portrait::image),
        color: None,
        bio: String::new(),
        joined: None,
        last_seen: SystemTime::now(),
        online_since,
        posts: Vec::new(),
    }
}

/// Kommt nach dem Verlauf ungelesen dazu: Anstupsen und eine lange
/// Nachricht, die umbricht.
#[must_use]
pub fn unread() -> Vec<ChatLine> {
    let raid = ChatArchive::channel(5);
    vec![
        ChatLine {
            from: "Jaina".into(),
            ..system(
                SystemKind::Poke,
                "stupst dich an: „Komm in den Raid-Kanal“",
                evening(0, 5),
            )
        },
        line(
            raid.clone(),
            "Sylvanas",
            "Mein Mikro ist kaputt, ich schreibe hier. Bitte den Tank nicht wieder vergessen zu heilen, das war letztes Mal knapp.",
            4,
            evening(0, 6),
        ),
        ChatLine {
            reactions: vec![
                Reaction {
                    emoji: "👍".into(),
                    by: vec!["Thrall".into(), "Jaina".into(), "Arthas".into()],
                    mine: true,
                },
                Reaction {
                    emoji: ":abendrot:".into(),
                    by: vec!["Jaina".into()],
                    mine: false,
                },
                Reaction {
                    emoji: "⚔️".into(),
                    by: vec!["Arthas".into()],
                    mine: false,
                },
            ],
            ..line(
                raid,
                "Sylvanas",
                "Und die Adds in Phase zwei zuerst, Taktik steht hier (https://wowhead.example/guide/lich-king#phase-2).",
                5,
                evening(0, 7),
            )
        },
        // Ein Album (echo-345): Text und sechs Bilder in einer Nachricht.
        ChatLine {
            images: vec![
                ChatImage {
                    id: DEMO_IMAGE.into(),
                    width: 640,
                    height: 360,
                    size: 0,
                };
                6
            ],
            ..line(
                ChatArchive::channel(5),
                "Jaina",
                "Screens vom Raid",
                6,
                evening(0, 8),
            )
        },
        system(
            SystemKind::Away,
            "Uther ist jetzt abwesend (Essen).",
            evening(0, 7),
        ),
        line(
            ChatArchive::channel(5),
            "Thrall",
            "Danke für die Bilder! Wir pullen gleich, alle bitte in den Raid-Kanal kommen und die Flasks nicht vergessen.",
            9,
            evening(0, 9),
        ),
    ]
}

#[must_use]
pub fn favorites() -> Vec<Favorite> {
    vec![
        Favorite {
            name: "Azeroth Voice".into(),
            address: "echo://voice.azeroth.example".into(),
            nickname: "Thrall".into(),
            server_password: None,
            default_channel: None,
            default_channel_password: None,
        },
        Favorite {
            name: "Gildenserver".into(),
            address: "gilde.example:9990".into(),
            nickname: "Thrall".into(),
            server_password: Some("geheim".into()),
            default_channel: None,
            default_channel_password: None,
        },
    ]
}

/// Steht fuer die Session in `--shot`: verbunden oder nicht, mit den
/// Daten von oben. Aktionen bleiben ohne Folgen.
#[derive(Debug)]
pub struct DemoLink {
    connected: bool,
    snapshot: Arc<ServerSnapshot>,
    events: Vec<EventKind>,
    empty_folders: bool,
}

impl DemoLink {
    /// Verbunden mit "Azeroth Voice", die ungelesenen Zeilen in der Queue.
    #[must_use]
    pub fn connected() -> Self {
        let mut events: Vec<EventKind> = unread().into_iter().map(EventKind::Chat).collect();
        events.reverse();
        Self {
            connected: true,
            snapshot: Arc::new(snapshot()),
            events,
            empty_folders: false,
        }
    }

    /// Fuegt dem Kanal einen laufenden Demo-Kinofilm hinzu (fuer `--view kino`).
    #[must_use]
    pub fn with_cinema(mut self) -> Self {
        let mut snap = (*self.snapshot).clone();
        snap.streams.push(StreamInfo {
            id: DEMO_CINEMA,
            owner: 4,
            kind: StreamKind::Kino,
            title: "Interstellar (2014) · 1080p BluRay".into(),
        });
        self.snapshot = Arc::new(snap);
        self
    }

    /// Niemand streamt (fuer `--view kino-leer`).
    #[must_use]
    pub fn without_streams(mut self) -> Self {
        let mut snap = (*self.snapshot).clone();
        snap.streams.clear();
        self.snapshot = Arc::new(snap);
        self
    }

    /// Demo-Baum mit einem Deep Channel ("Raids", 7 Mitglieder im Teilbaum)
    /// und einem verschachtelten Deep Channel ("Naxxramas 10") fuer `--shot`.
    /// Mit `inside = false` steht man draussen in der Eingangshalle, mit
    /// `inside = true` mitten im Raid.
    #[must_use]
    pub fn with_deep_channels(mut self, inside: bool) -> Self {
        let mut snap = (*self.snapshot).clone();
        for ch in &mut snap.channels {
            if matches!(ch.id, 4 | 6) {
                ch.is_deep = true;
            }
        }
        // Direkte Mitglieder in Raids (4) und im verschachtelten Naxx (6),
        // damit aussen > 5 Avatare (+N-Zaehler) und innen direkte Mitglieder
        // sichtbar sind.
        snap.clients.push(client(10, 4, "Baine"));
        snap.clients.push(client(11, 6, "Malfurion"));
        snap.clients.push(client(12, 6, "Velen"));
        if !inside && let Some(me) = snap.clients.iter_mut().find(|c| c.is_self) {
            me.channel = 2;
        }
        self.snapshot = Arc::new(snap);
        self
    }

    /// Jeder Ordner antwortet leer, damit `--shot` den leeren Ordner zeigt.
    #[must_use]
    pub fn with_empty_folders(mut self) -> Self {
        self.empty_folders = true;
        self
    }

    /// Ohne Verbindung: die Begruessung mit den Favoriten.
    #[must_use]
    pub fn disconnected() -> Self {
        Self {
            connected: false,
            snapshot: Arc::new(ServerSnapshot::default()),
            events: Vec::new(),
            empty_folders: false,
        }
    }
}

/// Kennung des Demo-Kinostreams im Raid-Kanal.
pub const DEMO_CINEMA: u16 = 22;

impl Link for DemoLink {
    fn state(&self) -> ConnectionState {
        if self.connected {
            ConnectionState::Connected
        } else {
            ConnectionState::Disconnected
        }
    }

    fn snapshot(&self) -> Arc<ServerSnapshot> {
        Arc::clone(&self.snapshot)
    }

    fn round_trip(&self) -> Option<Duration> {
        self.connected.then_some(ROUND_TRIP)
    }

    fn link_samples(&self) -> Vec<LinkSample> {
        if self.connected {
            link_samples()
        } else {
            Vec::new()
        }
    }

    fn connected_for(&self) -> Option<Duration> {
        self.connected.then_some(CONNECTED_FOR)
    }

    fn next_event(&mut self) -> Option<EventKind> {
        self.events.pop()
    }

    fn history(&self) -> Vec<ChatLine> {
        if self.connected {
            history()
        } else {
            Vec::new()
        }
    }

    /// Nur Dateien und Profile antworten, damit `--shot` sie zeigt.
    fn perform(&mut self, action: Action) {
        match action {
            Action::LoadFiles { folder } => {
                let mut listing = files(&folder);
                if self.empty_folders {
                    listing.entries.clear();
                }
                self.events.push(EventKind::Files(listing));
            }
            Action::LoadProfile(fingerprint) => {
                let profile = profile(&fingerprint).map(Box::new);
                self.events.push(EventKind::Profile {
                    fingerprint,
                    profile,
                });
            }
            _ => {}
        }
    }
}

/// Ein Ordner voller Raid-Kram.
#[must_use]
pub fn files(folder: &str) -> FileListing {
    let at = |days: u64, minutes: u64| {
        let t = evening(days, minutes);
        t.duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
    };
    let entry = |id: &str, name: &str, folder: bool, size: u64, by: &str, when: i64| FileEntryDto {
        id: id.to_owned(),
        name: name.to_owned(),
        is_folder: folder,
        size,
        uploaded_by_name: by.to_owned(),
        uploaded_at: when,
    };
    FileListing {
        folder: folder.to_owned(),
        entries: vec![
            entry("f1", "Logs", true, 0, "Jaina", at(3, 0)),
            entry("f2", "Taktik", true, 0, "Thrall", at(1, 20)),
            entry(
                "f3",
                "Lichkönig Phase 2.pdf",
                false,
                2_400_000,
                "Jaina",
                at(0, 2),
            ),
            entry("f4", "Wipe 14.png", false, 840_000, "Arthas", at(0, 4)),
            entry(
                "f5",
                "Kill-Video.mp4",
                false,
                412_000_000,
                "Sylvanas",
                at(1, 5),
            ),
            entry("f6", "Bossmusik.ogg", false, 6_100_000, "Thrall", at(9, 0)),
            entry("f7", "Addons.zip", false, 18_700_000, "Anduin", at(30, 0)),
        ],
        used: 1_340_000_000,
        limit: 10_000_000_000,
    }
}

/// Thrall spricht mit Pegel, Jaina ebenfalls; fuer `--shot`.
#[derive(Debug)]
pub struct DemoVoice;

/// Pegel von Thrall auf Bildschirmfotos.
const DEMO_LEVEL: f32 = 0.62;
/// Jaina spricht auf Bildschirmfotos.
const DEMO_TALKING: u16 = 2;

impl Voice for DemoVoice {
    fn apply(&mut self, _settings: &Settings) {}

    fn input_level(&self) -> f32 {
        DEMO_LEVEL
    }

    fn transmitting(&self) -> bool {
        true
    }

    fn talking(&self, client: u16) -> bool {
        client == DEMO_TALKING
    }

    fn anyone_talking(&self) -> bool {
        true
    }

    fn play(&mut self, _cue: Cue) {}

    fn reset(&mut self) {}

    fn devices(&self, direction: Direction) -> Vec<AudioDevice> {
        let names: &[&str] = match direction {
            Direction::Capture => &["Headset-Mikrofon (USB)", "Mikrofonarray (Realtek)"],
            Direction::Render => &["Headset (USB)", "Lautsprecher (Realtek)", "Monitor (HDMI)"],
        };
        names
            .iter()
            .enumerate()
            .map(|(i, name)| AudioDevice {
                id: format!("demo-{i}"),
                name: (*name).to_owned(),
                is_default: i == 0,
            })
            .collect()
    }

    fn poll(&mut self) -> Option<String> {
        None
    }
}

/// Die Version, die der erfundene Server in `--shot` verlangt (echo-358):
/// immer eine neuer als die eigene, damit das Bild zu jedem Stand passt.
#[must_use]
pub fn demo_update() -> crate::update::Version {
    crate::update::Version::parse(crate::app_status::VERSION)
        .unwrap_or(crate::update::Version::new(0, 0, 0))
        .next_minor()
}

/// Steht fuer `--shot` mitten im Download.
#[derive(Debug, Default)]
pub struct DemoUpdater {
    pending: Option<crate::update::UpdateEvent>,
}

/// So weit ist der erfundene Download.
const DEMO_UPDATE_PERCENT: f32 = 42.0;

impl crate::update::Updater for DemoUpdater {
    fn start(&mut self, _: crate::update::Version) {
        self.pending = Some(crate::update::UpdateEvent::Progress(DEMO_UPDATE_PERCENT));
    }

    fn poll(&mut self) -> Option<crate::update::UpdateEvent> {
        self.pending.take()
    }

    fn restart(&self) -> Result<(), crate::update::UpdateError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_server_is_consistent() {
        let snap = snapshot();
        assert_eq!(snap.me().map(|c| c.name.as_str()), Some("Thrall"));
        assert_eq!(snap.own_channel().map(|c| c.id), Some(5));
        assert!(
            snap.clients
                .iter()
                .all(|c| snap.channel(c.channel).is_some())
        );
        assert!(history().windows(2).all(|w| w[0].time <= w[1].time));
        assert_eq!(favorites().len(), 2);
    }

    #[test]
    fn the_demo_link_hands_out_its_events_in_order() {
        let mut link = DemoLink::connected();
        assert_eq!(link.state(), ConnectionState::Connected);
        assert_eq!(link.round_trip(), Some(ROUND_TRIP));
        assert!(
            matches!(link.next_event(), Some(EventKind::Chat(l)) if l.kind == Some(SystemKind::Poke))
        );
        link.perform(Action::Disconnect);
        assert_eq!(link.history().len(), history().len());
        let mut off = DemoLink::disconnected();
        assert_eq!(off.state(), ConnectionState::Disconnected);
        assert!(off.next_event().is_none() && off.history().is_empty());
        assert_eq!(off.round_trip(), None);
        assert_eq!(off.snapshot().version, 0);
    }
}

/// Der Bildschirm, den Sylvanas auf Bildschirmfotos teilt.
pub const DEMO_SCREEN: u16 = 21;

/// Groesse des erfundenen Bilds.
const DEMO_PICTURE: (u32, u32) = (640, 360);

/// Ein erfundener Bildschirm fuer `--shot`: eine Folie mit Titelbalken und
/// zwei Spalten, damit Seitenverhaeltnis und Einpassen zu sehen sind.
#[derive(Debug, Default)]
pub struct DemoScreen {
    watching: Option<u16>,
}

/// BGRA einer Farbe.
fn bgra(r: u8, g: u8, b: u8) -> [u8; 4] {
    [b, g, r, u8::MAX]
}

fn demo_picture() -> DecodedPicture {
    let (width, height) = DEMO_PICTURE;
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let pixel = if y < 48 {
                bgra(36, 52, 92)
            } else if (64..330).contains(&y) && (24..300).contains(&x) {
                bgra(232, 236, 244)
            } else if (64..330).contains(&y) && (340..616).contains(&x) {
                bgra(250, 214, 120)
            } else {
                bgra(250, 250, 252)
            };
            data.extend(pixel);
        }
    }
    DecodedPicture {
        width,
        height,
        bgra: data,
    }
}

impl Screen for DemoScreen {
    fn sources(&self) -> Vec<ScreenChoice> {
        Vec::new()
    }

    fn share(&mut self, _source: &ScreenSource, _audio_target: Option<LoopbackTarget>) {}

    fn stop_sharing(&mut self) {}

    fn sharing(&self) -> bool {
        false
    }

    fn keyframe_requested(&mut self, _stream_id: u16) {}

    fn watch(&mut self, stream: Option<u16>) {
        self.watching = stream;
    }

    fn watching(&self) -> Option<u16> {
        self.watching
    }

    fn set_preview_own(&mut self, _on: bool) {}

    fn previewing_own(&self) -> bool {
        false
    }

    fn picture(&self) -> Option<Arc<RenderImage>> {
        self.watching
            .and_then(|_| into_render_image(demo_picture()))
    }

    fn poll(&mut self) -> Option<String> {
        None
    }
}
