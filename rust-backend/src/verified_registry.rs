//! Verified Artists, Songwriters & Major Music Labels Registry (Tích Xanh).
//!
//! Used by `track_filter` to:
//! 1. Award a verified checkmark (`verified = true`) and strong original-track priority
//!    to songs released by recognized singers, songwriters, and major record labels.
//! 2. Detect and drop unverified / suspicious AI-farm uploads when verified originals exist
//!    or when an unverified channel uses generic AI-farm naming patterns.

use crate::track_filter::fold_words;

/// Major verified Vietnamese & International Singers, Rappers, Bands & Songwriters.
pub const VERIFIED_ARTISTS: &[&str] = &[
    // --- V-Pop / Indie / Rap Việt ---
    "son tung m tp",
    "son tung mtp",
    "den",
    "den vau",
    "hieuthuhai",
    "wren evans",
    "tlinh",
    "mck",
    "rpt mck",
    "obito",
    "low g",
    "binz",
    "karik",
    "justatee",
    "rhymastic",
    "soobin",
    "soobin hoang son",
    "my tam",
    "ha anh tuan",
    "phan manh quynh",
    "vu",
    "ngot",
    "ca hoi hoang",
    "chillies",
    "da lab",
    "hoang dung",
    "hoang thuy linh",
    "bich phuong",
    "min",
    "erik",
    "duc phuc",
    "hoa minzy",
    "truc nhan",
    "noo phuoc thinh",
    "dong nhi",
    "toc tien",
    "suboi",
    "vu cat tuong",
    "thuy chi",
    "trung quan",
    "trung quan idol",
    "bui anh tuan",
    "van mai huong",
    "huong tram",
    "bao anh",
    "chi pu",
    "amee",
    "grey d",
    "mono",
    "tang duy tan",
    "jack j97",
    "jack",
    "quang hung masterd",
    "rhyder",
    "duong domic",
    "captain boy",
    "phap kieu",
    "hurrykng",
    "negav",
    "wean",
    "marzuz",
    "my anh",
    "phuong my chi",
    "orange",
    "lyly",
    "anh tu",
    "anh tu atus",
    "quoc thien",
    "le hieu",
    "bang kieu",
    "le quyen",
    "dam vinh hung",
    "tuan hung",
    "miu le",
    "isaac",
    "lou hoang",
    "only c",
    "khac viet",
    "tien cookie",
    "trinh cong son",
    "pham duy",
    "duy manh",
    "dat g",
    "b ray",
    "bray",
    "andree right hand",
    "24k right",
    "double2t",
    "gill",
    "wxrdie",
    "hoang ton",
    "khoi",
    "thinh suy",
    "nguyen ha",
    "le cat trong ly",
    "hoang rob",
    "kien trinh",
    "madihu",
    "the flob",
    "7uppercuts",
    "buc tuong",
    "tung duong",
    "uyen linh",
    "ha tran",
    "tran thu ha",
    "my linh",
    "hong nhung",
    "thanh lam",
    "quang dung",
    "ho ngoc ha",
    "lam truong",
    "dan truong",
    "cam ly",
    "ung hoang phuc",
    "thieu bao tram",
    "juky san",
    "phuong ly",
    "vstra",
    "touliver",
    "slimv",
    "k imm",
    "trid minh",
    "shiki",
    "linh cao",
    "dinh tung huy",
    "quan a p",
    "quan ap",
    "kai dinh",
    "xesi",
    "masew",
    "k icm",
    // --- US-UK / Global ---
    "taylor swift",
    "the weeknd",
    "billie eilish",
    "bruno mars",
    "ed sheeran",
    "justin bieber",
    "ariana grande",
    "dua lipa",
    "adele",
    "coldplay",
    "maroon 5",
    "imagine dragons",
    "post malone",
    "drake",
    "kendrick lamar",
    "sza",
    "olivia rodrigo",
    "sabrina carpenter",
    "charlie puth",
    "shawn mendes",
    "lady gaga",
    "rihanna",
    "beyonce",
    "eminem",
    "travis scott",
    "lana del rey",
    "harry styles",
    "sam smith",
    "sia",
    "katy perry",
    "alan walker",
    "marshmello",
    "calvin harris",
    "david guetta",
    "avicii",
    "kygo",
    "the chainsmokers",
    "onerepublic",
    "linkin park",
    "queen",
    "michael jackson",
    "lauv",
    "keshi",
    "joji",
    "cigarettes after sex",
    "arctic monkeys",
    "radiohead",
    "daft punk",
    "selena gomez",
    "miley cyrus",
    "doja cat",
    "kanye west",
    "ye",
    "frank ocean",
    "tyler the creator",
    "john legend",
    "alicia keys",
    "camila cabello",
    "halsey",
    "khalid",
    "troye sivan",
    "conan gray",
    "gracie abrams",
    "chappell roan",
    "benson boone",
    // --- K-Pop / J-Pop / C-Pop ---
    "bts",
    "blackpink",
    "iu",
    "newjeans",
    "aespa",
    "seventeen",
    "twice",
    "stray kids",
    "bigbang",
    "g dragon",
    "taeyeon",
    "jung kook",
    "jungkook",
    "jimin",
    "rose",
    "jennie",
    "lisa",
    "le sserafim",
    "ive",
    "g i dle",
    "exo",
    "red velvet",
    "nct",
    "nct 127",
    "nct dream",
    "tomorrow x together",
    "enhypen",
    "babymonster",
    "illit",
    "psy",
    "zico",
    "dean",
    "crush",
    "heize",
    "bol4",
    "akmu",
    "day6",
    "yoasobi",
    "kenshi yonezu",
    "fujii kaze",
    "ado",
    "official hige dandism",
    "mrs green apple",
    "radwimps",
    "aimyon",
    "vaundy",
    "king gnu",
    "lisa",
    "jay chou",
    "chau kiet luan",
    "g e m",
    "jj lin",
];

/// Major Verified Music Labels, Distributors & Management Companies (Công ty chủ quản có tích xanh).
pub const VERIFIED_LABELS: &[&str] = &[
    // --- Vietnam Labels & Management ---
    "m tp entertainment",
    "mtp entertainment",
    "m tp talent",
    "spacespeakers",
    "spacespeakers label",
    "st 319",
    "st 319 entertainment",
    "1989s entertainment",
    "s hube",
    "s hube label",
    "universal music vietnam",
    "sony music vietnam",
    "warner music vietnam",
    "yin yang media",
    "believe music",
    "metub",
    "pops music",
    "nomad mgmt",
    "great entertainment",
    "g5r squad",
    "evb records",
    "ben thanh audio",
    "phuong nam film",
    "thuy nga",
    "lang van",
    "hang dia thoi dai",
    "times records",
    "lp club",
    "inq international",
    "6th sense entertainment",
    "wepro entertainment",
    "may lang thang",
    "vie channel",
    // --- Global & Asian Major Labels ---
    "universal music",
    "republic records",
    "interscope records",
    "island records",
    "def jam",
    "capitol records",
    "geffen records",
    "sony music",
    "columbia records",
    "rca records",
    "epic records",
    "arista records",
    "warner music",
    "warner records",
    "atlantic records",
    "elektra",
    "parlophone",
    "hybe",
    "hybe labels",
    "bighit music",
    "ador",
    "source music",
    "pledis",
    "yg entertainment",
    "theblacklabel",
    "sm entertainment",
    "jyp entertainment",
    "cube entertainment",
    "starship entertainment",
    "kakao entertainment",
    "stone music",
    "1thek",
    "genie music",
    "avex",
    "pony canyon",
    "king records",
    "88rising",
    "monstercat",
    "spinnin records",
    "owsla",
    "vevo",
];

/// Suspicious generic upload-farm tokens often used by unverified AI music channels.
const SUSPICIOUS_AI_CHANNEL_TOKENS: &[&str] = &[
    "ai",
    "suno",
    "udio",
    "music ai",
    "nhac ai",
    "auto music",
    "chill vibes",
    "lofi girl",
    "study beats",
    "music box",
    "top hits",
    "best songs",
    "trending music",
    "relaxing music",
    "sleep music",
    "background music",
    "no copyright",
    "royalty free",
];

/// Returns `true` if the artist or album matches a verified artist, songwriter, or major label.
pub fn is_verified_artist_or_label(artist: &str, album: &str) -> bool {
    let raw_artist = artist.trim();
    if raw_artist.is_empty() {
        return false;
    }

    // Check each collaborator segment (split by ',', '&', ';', '•', 'x')
    for part in raw_artist.split([',', '&', ';', '•']) {
        let cleaned = part
            .trim()
            .trim_end_matches(" - Topic")
            .trim_end_matches(" Official")
            .trim();
        let folded = fold_words(cleaned).join(" ");
        if folded.is_empty() {
            continue;
        }
        if VERIFIED_ARTISTS.contains(&folded.as_str())
            || VERIFIED_LABELS.contains(&folded.as_str())
        {
            return true;
        }
    }

    // Also check padded phrase across artist + album for major label credits
    let combined = format!(" {} ", fold_words(&format!("{} {}", artist, album)).join(" "));
    VERIFIED_LABELS
        .iter()
        .any(|label| combined.contains(&format!(" {} ", label)))
}

/// Returns `true` if an unverified channel uses generic AI-farm / spam channel naming.
pub fn is_suspicious_unverified_channel(artist: &str, album: &str) -> bool {
    if is_verified_artist_or_label(artist, album) {
        return false;
    }
    let combined = format!(" {} ", fold_words(&format!("{} {}", artist, album)).join(" "));
    SUSPICIOUS_AI_CHANNEL_TOKENS
        .iter()
        .any(|tok| combined.contains(&format!(" {} ", tok)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_verified_vn_and_global_artists_and_labels() {
        assert!(is_verified_artist_or_label("Sơn Tùng M-TP", "Single"));
        assert!(is_verified_artist_or_label("Đen Vâu, Min", "Single"));
        assert!(is_verified_artist_or_label("HIEUTHUHAI", "Ai Cũng Phải Bắt Đầu Từ Đâu Đó"));
        assert!(is_verified_artist_or_label("Taylor Swift", "Midnights"));
        assert!(is_verified_artist_or_label("NewJeans", "ADOR"));
        assert!(is_verified_artist_or_label("Unknown Indie", "SpaceSpeakers Label"));
        assert!(is_verified_artist_or_label("Ca Sĩ Mới", "Universal Music Vietnam"));
    }

    #[test]
    fn flags_suspicious_unverified_ai_farm_channels() {
        assert!(!is_verified_artist_or_label("Chill Vibes Music AI", "Top Hits"));
        assert!(is_suspicious_unverified_channel("Chill Vibes Music AI", "Top Hits"));
        assert!(is_suspicious_unverified_channel("Relaxing Music Studio", "No Copyright"));
        assert!(!is_suspicious_unverified_channel("Sơn Tùng M-TP", "Top Hits"));
    }
}
