package dev.aurawave.core

/**
 * Verified Artists, Songwriters & Major Music Labels Registry (Tích Xanh) for Android:
 * - Grants verified checkmark (`isVerified = true`) and top search priority to real artists & major labels
 * - Flags suspicious unverified AI-farm channels so AI music is eliminated even without "AI" in the title
 */
object VerifiedMusicRegistry {
    val verifiedArtists: Set<String> = setOf(
        // --- V-Pop / Indie / Rap Việt ---
        "son tung m tp", "son tung mtp", "den", "den vau", "hieuthuhai", "wren evans",
        "tlinh", "mck", "rpt mck", "obito", "low g", "binz", "karik", "justatee",
        "rhymastic", "soobin", "soobin hoang son", "my tam", "ha anh tuan", "phan manh quynh",
        "vu", "ngot", "ca hoi hoang", "chillies", "da lab", "hoang dung", "hoang thuy linh",
        "bich phuong", "min", "erik", "duc phuc", "hoa minzy", "truc nhan", "noo phuoc thinh",
        "dong nhi", "toc tien", "suboi", "vu cat tuong", "thuy chi", "trung quan", "trung quan idol",
        "bui anh tuan", "van mai huong", "huong tram", "bao anh", "chi pu", "amee", "grey d",
        "mono", "tang duy tan", "jack j97", "jack", "quang hung masterd", "rhyder", "duong domic",
        "captain boy", "phap kieu", "hurrykng", "negav", "wean", "marzuz", "my anh", "phuong my chi",
        "orange", "lyly", "anh tu", "anh tu atus", "quoc thien", "le hieu", "bang kieu", "le quyen",
        "dam vinh hung", "tuan hung", "miu le", "isaac", "lou hoang", "only c", "khac viet",
        "tien cookie", "trinh cong son", "pham duy", "duy manh", "dat g", "b ray", "bray",
        "andree right hand", "24k right", "double2t", "gill", "wxrdie", "hoang ton", "khoi",
        "thinh suy", "nguyen ha", "le cat trong ly", "hoang rob", "kien trinh", "madihu",
        "the flob", "7uppercuts", "buc tuong", "tung duong", "uyen linh", "ha tran", "tran thu ha",
        "my linh", "hong nhung", "thanh lam", "quang dung", "ho ngoc ha", "lam truong", "dan truong",
        "cam ly", "ung hoang phuc", "thieu bao tram", "juky san", "phuong ly", "vstra", "touliver",
        "slimv", "trid minh", "shiki", "linh cao", "dinh tung huy", "quan a p", "quan ap",
        "kai dinh", "xesi", "masew",
        // --- US-UK / Global ---
        "taylor swift", "the weeknd", "billie eilish", "bruno mars", "ed sheeran", "justin bieber",
        "ariana grande", "dua lipa", "adele", "coldplay", "maroon 5", "imagine dragons",
        "post malone", "drake", "kendrick lamar", "sza", "olivia rodrigo", "sabrina carpenter",
        "charlie puth", "shawn mendes", "lady gaga", "rihanna", "beyonce", "eminem", "travis scott",
        "lana del rey", "harry styles", "sam smith", "sia", "katy perry", "alan walker", "marshmello",
        "calvin harris", "david guetta", "avicii", "kygo", "the chainsmokers", "onerepublic",
        "linkin park", "queen", "michael jackson", "lauv", "keshi", "joji", "cigarettes after sex",
        "arctic monkeys", "radiohead", "daft punk", "selena gomez", "miley cyrus", "doja cat",
        "kanye west", "ye", "frank ocean", "tyler the creator", "john legend", "alicia keys",
        "camila cabello", "halsey", "khalid", "troye sivan", "conan gray", "gracie abrams",
        "chappell roan", "benson boone",
        // --- K-Pop / J-Pop / C-Pop ---
        "bts", "blackpink", "iu", "newjeans", "aespa", "seventeen", "twice", "stray kids",
        "bigbang", "g dragon", "taeyeon", "jung kook", "jungkook", "jimin", "rose", "jennie",
        "lisa", "le sserafim", "ive", "g i dle", "exo", "red velvet", "nct", "nct 127", "nct dream",
        "tomorrow x together", "enhypen", "babymonster", "illit", "psy", "zico", "dean", "crush",
        "heize", "bol4", "akmu", "day6", "yoasobi", "kenshi yonezu", "fujii kaze", "ado",
        "official hige dandism", "mrs green apple", "radwimps", "aimyon", "vaundy", "king gnu",
        "jay chou", "chau kiet luan", "g e m", "jj lin"
    )

    val verifiedLabels: Set<String> = setOf(
        // --- Vietnam Labels & Management ---
        "m tp entertainment", "mtp entertainment", "m tp talent", "spacespeakers",
        "spacespeakers label", "st 319", "st 319 entertainment", "1989s entertainment",
        "s hube", "s hube label", "universal music vietnam", "sony music vietnam",
        "warner music vietnam", "yin yang media", "believe music", "metub", "pops music",
        "nomad mgmt", "great entertainment", "g5r squad", "evb records", "ben thanh audio",
        "phuong nam film", "thuy nga", "lang van", "hang dia thoi dai", "times records",
        "lp club", "inq international", "6th sense entertainment", "wepro entertainment",
        "may lang thang", "vie channel",
        // --- Global & Asian Major Labels ---
        "universal music", "republic records", "interscope records", "island records",
        "def jam", "capitol records", "geffen records", "sony music", "columbia records",
        "rca records", "epic records", "arista records", "warner music", "warner records",
        "atlantic records", "elektra", "parlophone", "hybe", "hybe labels", "bighit music",
        "ador", "source music", "pledis", "yg entertainment", "theblacklabel",
        "sm entertainment", "jyp entertainment", "cube entertainment", "starship entertainment",
        "kakao entertainment", "stone music", "1thek", "genie music", "avex",
        "pony canyon", "king records", "88rising", "monstercat", "spinnin records", "owsla", "vevo"
    )

    private val suspiciousAiChannelTokens = listOf(
        "ai", "suno", "udio", "music ai", "nhac ai", "auto music", "chill vibes",
        "lofi girl",
        "study beats", "music box", "top hits", "best songs", "trending music",
        "relaxing music", "sleep music", "background music", "no copyright", "royalty free"
    )

    fun isVerified(artist: String, album: String = ""): Boolean {
        val raw = artist.trim()
        if (raw.isEmpty()) return false
        val parts = raw.split(',', '&', ';', '•')
        for (part in parts) {
            val cleaned = part.trim()
                .removeSuffix(" - Topic")
                .removeSuffix(" Official")
                .trim()
            val folded = TrackClassifier.fold(cleaned)
            if (folded.isNotEmpty() && (folded in verifiedArtists || folded in verifiedLabels)) {
                return true
            }
        }
        val combined = " ${TrackClassifier.fold("$artist $album")} "
        return verifiedLabels.any { combined.contains(" $it ") }
    }

    fun isSuspiciousUnverifiedChannel(artist: String, album: String = ""): Boolean {
        if (isVerified(artist, album)) return false
        val combined = " ${TrackClassifier.fold("$artist $album")} "
        return suspiciousAiChannelTokens.any { combined.contains(" $it ") }
    }
}
