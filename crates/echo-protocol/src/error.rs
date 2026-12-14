/// Was beim Lesen oder Schreiben des Protokolls schiefgehen kann. Der Text
/// ist Englisch und fuer Logs; die Oberflaeche nennt ihn hoechstens als Detail
/// (echo-326).
#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("message too large: {0} bytes")]
    TooLarge(usize),

    #[error("invalid message length {0}")]
    InvalidLength(u32),

    #[error("stream ended inside a message")]
    Truncated,

    #[error("unreadable message: {0}")]
    Malformed(#[from] postcard::Error),

    #[error("line: {0}")]
    Io(#[from] std::io::Error),

    #[error("voice frame too short: {0} bytes")]
    ShortVoiceFrame(usize),

    #[error("video frame too short: {0} bytes")]
    ShortVideoFrame(usize),

    #[error("unknown voice frame kind: {0}")]
    UnknownFrameKind(u8),

    #[error("key: {0}")]
    Key(String),
}
