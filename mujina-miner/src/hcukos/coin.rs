//! hcukOS 13-coin selector + Auto detection (ported from hcukOS NerdQX
//! `main/hashchaser/hc_coin.h`, including the v2.1.0-rc3 whole-token
//! `5trat` rule: "5tratumOS" in StratumOS coinbase tags is NOT 5TRAT).

pub const COIN_AUTO: u8 = 0;
pub const COIN_BTC: u8 = 1;
pub const COIN_BCH: u8 = 2;
pub const COIN_XEC: u8 = 3;
pub const COIN_DGB: u8 = 4;
pub const COIN_LCC: u8 = 5;
pub const COIN_PPC: u8 = 6;
pub const COIN_NMC: u8 = 7;
pub const COIN_AUR: u8 = 8;
pub const COIN_BC2: u8 = 9;
pub const COIN_FB: u8 = 10;
pub const COIN_BCH2: u8 = 11;
pub const COIN_5TRAT: u8 = 12;
pub const COIN_COUNT: u8 = 13;

/// Tickers in selector order (Auto first).
pub const TICKERS: [&str; 13] = [
    "Auto", "BTC", "BCH", "XEC", "DGB", "LCC", "PPC", "NMC", "AUR", "BC2", "FB", "BCH2", "5TRAT",
];

pub fn ticker(id: u8) -> &'static str {
    if (id as usize) < TICKERS.len() && id != COIN_AUTO {
        TICKERS[id as usize]
    } else if id == COIN_AUTO {
        "Auto"
    } else {
        "?"
    }
}

/// Ticker (any case) or "auto"/"" -> id.
pub fn from_ticker(s: &str) -> Option<u8> {
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("auto") {
        return Some(COIN_AUTO);
    }
    (COIN_BTC..COIN_COUNT).find(|&i| s.eq_ignore_ascii_case(TICKERS[i as usize]))
}

fn is_alnum(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

/// Whole-token, case-insensitive match (token = run of [A-Za-z0-9]).
pub fn has_token(hay: &str, word: &str) -> bool {
    let h = hay.as_bytes();
    let w = word.as_bytes();
    let mut i = 0;
    while i < h.len() {
        if !is_alnum(h[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < h.len() && is_alnum(h[i]) {
            i += 1;
        }
        if i - start == w.len() && h[start..i].eq_ignore_ascii_case(w) {
            return true;
        }
    }
    false
}

pub fn has_sub(hay: &str, word: &str) -> bool {
    let h = hay.to_ascii_lowercase();
    h.contains(&word.to_ascii_lowercase())
}

/// Coin hint from a pool label (host, name or user string).
pub fn from_label(s: &str) -> u8 {
    if s.is_empty() {
        return COIN_AUTO;
    }
    if has_token(s, "5trat") {
        return COIN_5TRAT;
    }
    if ["bch2", "bch-2", "bitcoincash2", "bitcoincashii", "bitcoin-cash-2", "bitcoin-cash-ii"]
        .iter()
        .any(|w| has_sub(s, w))
    {
        return COIN_BCH2;
    }
    if has_sub(s, "fractal") || has_sub(s, "fracattack") || has_token(s, "fb") {
        return COIN_FB;
    }
    if has_sub(s, "bitcoincash")
        || has_sub(s, "bitcoin-cash")
        || has_sub(s, "bitcoin cash")
        || has_token(s, "bch")
        || has_token(s, "bchn")
    {
        return COIN_BCH;
    }
    if has_sub(s, "litecoincash") || has_sub(s, "litecoin-cash") || has_token(s, "lcc") {
        return COIN_LCC;
    }
    if has_sub(s, "ecash") || has_token(s, "xec") {
        return COIN_XEC;
    }
    if has_sub(s, "digibyte") || has_token(s, "dgb") {
        return COIN_DGB;
    }
    if has_sub(s, "peercoin") || has_token(s, "ppc") {
        return COIN_PPC;
    }
    if has_sub(s, "namecoin") || has_token(s, "nmc") {
        return COIN_NMC;
    }
    if has_sub(s, "auroracoin") || has_token(s, "aur") {
        return COIN_AUR;
    }
    if ["bitcoinii", "bitcoin-ii", "bitcoin_ii", "bitcoin ii", "bitcoin2", "bc2"]
        .iter()
        .any(|w| has_sub(s, w))
    {
        return COIN_BC2;
    }
    if has_sub(s, "bitcoin") || has_token(s, "btc") {
        return COIN_BTC;
    }
    COIN_AUTO
}

/// Resolve the displayed coin: manual selection wins, else host, else user.
pub fn resolve(manual: u8, host: &str, user: &str) -> u8 {
    if manual != COIN_AUTO && manual < COIN_COUNT {
        return manual;
    }
    let c = from_label(host);
    if c != COIN_AUTO {
        return c;
    }
    let c = from_label(user);
    if c != COIN_AUTO {
        return c;
    }
    COIN_BTC
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_trat_whole_token_only() {
        assert_eq!(from_label("stratum+tcp://pool.5trat.com:3333"), COIN_5TRAT);
        assert_eq!(from_label("5TRAT"), COIN_5TRAT);
        assert_eq!(from_label("solo/5trat/x"), COIN_5TRAT);
        assert_eq!(from_label("5trat-solo.example"), COIN_5TRAT);
        // rc3 fix: StratumOS coinbase signature must not be read as 5TRAT
        assert_eq!(from_label("mined by Tabit on 5tratumOS/"), COIN_AUTO);
        assert_eq!(from_label("5tratumos"), COIN_AUTO);
        assert_eq!(from_label("x5trat"), COIN_AUTO);
    }

    #[test]
    fn labels() {
        assert_eq!(from_label("stratum+tcp://bch.example.com:3333"), COIN_BCH);
        assert_eq!(from_label("bch2-pool"), COIN_BCH2);
        assert_eq!(from_label("fractal.pool"), COIN_FB);
        assert_eq!(from_label("bitcoin-ii.pool"), COIN_BC2);
        assert_eq!(from_label("public-pool.io"), COIN_AUTO);
        assert_eq!(from_label("xec.pool"), COIN_XEC);
        assert_eq!(from_label("dgb.pool"), COIN_DGB);
    }

    #[test]
    fn resolve_manual_and_default() {
        assert_eq!(resolve(COIN_BCH, "5trat.pool", ""), COIN_BCH);
        assert_eq!(resolve(COIN_AUTO, "pool.example", ""), COIN_BTC);
        assert_eq!(resolve(COIN_AUTO, "pool.example", "bc1q.5trat"), COIN_5TRAT);
        assert_eq!(from_ticker("5trat"), Some(COIN_5TRAT));
        assert_eq!(from_ticker("Auto"), Some(COIN_AUTO));
        assert_eq!(from_ticker("doge"), None);
        assert_eq!(ticker(COIN_5TRAT), "5TRAT");
        assert_eq!(TICKERS.len(), 13);
    }
}

// ---------------------------------------------------------------------------
// beta.10: block-template decoding + live coin detection (NerdQX hc_coin.h /
// hc_coinbase.h parity). The displayed coin of a slot follows the connection it
// is mining on now: payout-address format first, then a manual choice, then the
// pool host / name, the coinbase text and the chain height.
// ---------------------------------------------------------------------------

/// What the coinbase of a slot's latest job tells us.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TemplateInfo {
    pub height: u32,
    /// printable coinbase text after the height
    pub tag: String,
    /// sum of all outputs (subsidy + fees), in the coin's smallest unit
    pub total_sat: u64,
    /// an OP_RETURN output starting aa21a9ed (segwit commitment)
    pub witness_commit: bool,
}

fn varint(b: &[u8], p: &mut usize) -> Option<u64> {
    let f = *b.get(*p)?;
    *p += 1;
    let n = match f {
        0xfd => 2,
        0xfe => 4,
        0xff => 8,
        _ => return Some(f as u64),
    };
    let mut v = 0u64;
    for i in 0..n {
        v |= (*b.get(*p + i)? as u64) << (8 * i);
    }
    *p += n;
    Some(v)
}

/// Decode the coinbase built from coinbase1 || extranonce1 || extranonce2(zeros) || coinbase2.
/// The extranonces sit inside the scriptSig, so zero bytes there do not change the height,
/// the outputs or the witness commitment.
pub fn decode_coinbase(cb1: &[u8], en1: &[u8], en2_len: usize, cb2: &[u8]) -> Option<TemplateInfo> {
    let mut b = Vec::with_capacity(cb1.len() + en1.len() + en2_len + cb2.len());
    b.extend_from_slice(cb1);
    b.extend_from_slice(en1);
    b.extend(std::iter::repeat(0u8).take(en2_len));
    b.extend_from_slice(cb2);
    let mut p = 4usize; // version
    if b.len() < 10 {
        return None;
    }
    if b.get(4) == Some(&0x00) && b.get(5) == Some(&0x01) {
        p += 2; // segwit marker + flag
    }
    if varint(&b, &mut p)? != 1 {
        return None;
    }
    p += 36; // null prevout
    let sig_len = varint(&b, &mut p)? as usize;
    if sig_len > 164 || p + sig_len > b.len() {
        return None;
    }
    let sig_start = p;
    let sig_end = p + sig_len;
    let mut info = TemplateInfo::default();
    let mut tag_from = sig_start;
    let op = b[sig_start];
    if (1..=8).contains(&op) && sig_start + 1 + op as usize <= sig_end {
        let mut h = 0u32;
        for i in 0..(op as usize).min(4) {
            h |= (b[sig_start + 1 + i] as u32) << (8 * i);
        }
        info.height = h;
        tag_from = sig_start + 1 + op as usize;
    } else if (0x51..=0x60).contains(&op) {
        info.height = (op - 0x50) as u32;
        tag_from = sig_start + 1;
    }
    // printable runs of >= 5 chars, joined by a space
    let mut tag = String::new();
    let mut i = tag_from;
    while i < sig_end {
        let mut j = i;
        while j < sig_end && (0x20..0x7f).contains(&b[j]) {
            j += 1;
        }
        if j - i >= 5 {
            if !tag.is_empty() {
                tag.push(' ');
            }
            tag.push_str(&String::from_utf8_lossy(&b[i..j]));
        }
        i = j + 1;
    }
    info.tag = tag.trim().chars().take(96).collect();
    p = sig_end + 4; // sequence
    let n_out = varint(&b, &mut p)?;
    if n_out == 0 || n_out > 10000 {
        return None;
    }
    for _ in 0..n_out {
        let mut sat = 0u64;
        for i in 0..8 {
            sat |= (*b.get(p + i)? as u64) << (8 * i);
        }
        p += 8;
        let spk_len = varint(&b, &mut p)? as usize;
        if p + spk_len > b.len() {
            return None;
        }
        info.total_sat = info.total_sat.saturating_add(sat);
        if spk_len >= 6 && b[p] == 0x6a && b[p + 2] == 0xaa && b[p + 3] == 0x21 && b[p + 4] == 0xa9 && b[p + 5] == 0xed {
            info.witness_commit = true;
        }
        p += spk_len;
    }
    Some(info)
}

fn cash_poly_step(c: u64, d: u8) -> u64 {
    let c0 = (c >> 35) as u8;
    let mut c = ((c & 0x07ff_ffff_ff) << 5) ^ d as u64;
    if c0 & 0x01 != 0 {
        c ^= 0x98f2_bc8e_61;
    }
    if c0 & 0x02 != 0 {
        c ^= 0x79b7_6d99_e2;
    }
    if c0 & 0x04 != 0 {
        c ^= 0xf33e_5fb3_c4;
    }
    if c0 & 0x08 != 0 {
        c ^= 0xae2e_abe2_a8;
    }
    if c0 & 0x10 != 0 {
        c ^= 0x1e4f_43e4_70;
    }
    c
}

/// BCH cashaddr without the "bitcoincash:" prefix (charset + checksum), worker suffix ignored.
pub fn bare_cashaddr_is_bch(u: &str) -> bool {
    const CS: &[u8] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
    let mut v = Vec::new();
    for ch in u.bytes() {
        if ch == b'.' || ch == b'_' {
            break;
        }
        let lc = ch.to_ascii_lowercase();
        match CS.iter().position(|&c| c == lc) {
            Some(i) if v.len() < 60 => v.push(i as u8),
            _ => return false,
        }
    }
    if v.len() != 42 && v.len() != 56 {
        return false;
    }
    let mut c = 1u64;
    for &p in b"bitcoincash" {
        c = cash_poly_step(c, p & 0x1f);
    }
    c = cash_poly_step(c, 0);
    for d in v {
        c = cash_poly_step(c, d);
    }
    c == 1
}

fn is_b58(c: u8) -> bool {
    c.is_ascii_alphanumeric() && !matches!(c, b'0' | b'O' | b'I' | b'l')
}

/// Coin from the stratum user ("<address>.<worker>"): address prefix / format.
pub fn from_user_address(u: &str) -> u8 {
    let u = u.trim();
    if u.is_empty() {
        return COIN_AUTO;
    }
    let l = u.to_ascii_lowercase();
    if l.starts_with("bitcoincash:") {
        return COIN_BCH;
    }
    if l.starts_with("ecash:") {
        return COIN_XEC;
    }
    if l.starts_with("bc1") {
        return COIN_BTC;
    }
    if l.starts_with("dgb1") {
        return COIN_DGB;
    }
    if l.starts_with("lcc1") {
        return COIN_LCC;
    }
    if l.starts_with("pc1") {
        return COIN_PPC;
    }
    if l.starts_with("nc1") {
        return COIN_NMC;
    }
    if bare_cashaddr_is_bch(u) {
        return COIN_BCH;
    }
    let b = u.as_bytes();
    let mut n = 0;
    while n < b.len() && b[n] != b'.' && b[n] != b'_' && is_b58(b[n]) {
        n += 1;
    }
    if (26..=35).contains(&n) && (n == b.len() || b[n] == b'.' || b[n] == b'_') {
        match b[0] {
            b'D' => return COIN_DGB,
            b'C' => return COIN_LCC,
            b'P' => return COIN_PPC,
            b'M' | b'N' => return COIN_NMC,
            b'A' => return COIN_AUR,
            _ => {}
        }
    }
    COIN_AUTO
}

fn btc_height_plausible(height: u32, now: i64) -> bool {
    if now <= 0 {
        return true;
    }
    let exp = 840000.0 + (now as f64 - 1713571767.0) / 600.0;
    (height as f64 - exp).abs() <= exp * 0.04
}

fn aur_height_plausible(height: u32, now: i64) -> bool {
    if now <= 0 {
        return (4500000..=9000000).contains(&height);
    }
    let exp = 5977500.0 + (now as f64 - 1796774400.0) / 60.5;
    (height as f64 - exp).abs() <= exp * 0.04
}

fn dgb_height_plausible(height: u32, now: i64) -> bool {
    if now <= 0 {
        return (20000000..=30000000).contains(&height);
    }
    let exp = 24743410.0 + (now as f64 - 1797379359.0) / 15.0;
    (height as f64 - exp).abs() <= exp * 0.12
}

/// Coin named by the chain itself (height range / subsidy), NerdQX `detectCoin` tail.
fn from_chain(t: &TemplateInfo, now: i64) -> u8 {
    let tag = from_label(&t.tag);
    if tag != COIN_AUTO {
        return tag;
    }
    if dgb_height_plausible(t.height, now) {
        return COIN_DGB;
    }
    if aur_height_plausible(t.height, now) && (50000000..=100000000000).contains(&t.total_sat) {
        return COIN_AUR;
    }
    COIN_AUTO
}

/// beta.10: the coin a slot is really mining.
///
/// 1. The payout-address format of the stratum user is the truth about the chain
///    (NerdQX: "a payout-address format is the truth about the chain"). A manual
///    coin or pool name left over from another coin cannot override it, which is
///    how a slot saved as "BTC" but mining to a `bitcoincash:` address showed BTC.
/// 2. Otherwise a manual choice wins (NerdQX CSRC_MANUAL).
/// 3. Otherwise host / user labels, coinbase text, then chain height (DGB / AUR).
/// 4. Otherwise BTC.
pub fn resolve_live(manual: u8, host: &str, user: &str, tpl: Option<&TemplateInfo>, now: i64) -> u8 {
    let a = from_user_address(user);
    if a != COIN_AUTO {
        return a;
    }
    if manual != COIN_AUTO && manual < COIN_COUNT {
        return manual;
    }
    let c = from_label(host);
    if c != COIN_AUTO {
        return c;
    }
    let c = from_label(user);
    if c != COIN_AUTO {
        return c;
    }
    if let Some(t) = tpl {
        let c = from_chain(t, now);
        if c != COIN_AUTO {
            return c;
        }
    }
    COIN_BTC
}

/// Target block spacing in seconds, for the estimated network hashrate.
pub fn block_seconds(coin: u8) -> f64 {
    match coin {
        COIN_DGB => 15.0,
        COIN_FB => 30.0,
        COIN_LCC => 150.0,
        COIN_AUR => 60.0,
        COIN_PPC => 600.0,
        _ => 600.0,
    }
}

/// Estimated network hashrate (H/s) from the network difficulty.
pub fn network_hashrate(coin: u8, difficulty: f64) -> f64 {
    difficulty * 4294967296.0 / block_seconds(coin)
}

/// Display colour of a coin ticker (hcukPOOL ticker colours; BTC orange, BCH green).
pub fn colour(ticker: &str) -> &'static str {
    match ticker.to_ascii_uppercase().as_str() {
        "BTC" => "#F7931A",
        "BCH" => "#0AC18E",
        "DGB" => "#0088FF",
        "XEC" => "#0074C2",
        _ => "#2DD4BF",
    }
}

#[cfg(test)]
mod beta10_tests {
    use super::*;
    use crate::job_source::test_blocks::block_881423;

    const BCH_ADDR: &str = "bitcoincash:qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqfnhks603.Rig-1";

    #[test]
    fn decodes_real_btc_coinbase_height_and_tag() {
        let t = decode_coinbase(
            block_881423::coinbase1_bytes(),
            block_881423::extranonce1_bytes(),
            block_881423::extranonce2_bytes().len(),
            block_881423::coinbase2_bytes(),
        )
        .expect("decoded");
        assert_eq!(t.height, 881423);
        assert!(t.tag.contains("mined by 256 Foundation"), "tag {:?}", t.tag);
        assert!(t.witness_commit);
        assert!(t.total_sat >= 312_500_000);
    }

    #[test]
    fn address_format_detection() {
        assert_eq!(from_user_address(BCH_ADDR), COIN_BCH);
        assert_eq!(from_user_address("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4.w"), COIN_BTC);
        assert_eq!(from_user_address("dgb1qw508d6qejxtdg4y5r3zarvary0c5xw7k.w"), COIN_DGB);
        assert_eq!(from_user_address("qpm2qsznhks23z7629mms6s4cwef74vcwvy22gdx6a.rig1"), COIN_BCH);
        assert_eq!(from_user_address("qpm2qsznhks23z7629mms6s4cwef74vcwvy22gdx6b"), COIN_AUTO);
        assert_eq!(from_user_address("worker-only"), COIN_AUTO);
    }

    #[test]
    fn stale_manual_btc_on_bch_address_shows_bch() {
        // Slot saved as BTC, connected to a BCH pool with a bitcoincash: payout address.
        assert_eq!(resolve_live(COIN_BTC, "stratum+tcp://pool.example:4347", BCH_ADDR, None, 0), COIN_BCH);
        // Auto on the same connection is BCH as well.
        assert_eq!(resolve_live(COIN_AUTO, "stratum+tcp://pool.example:4347", BCH_ADDR, None, 0), COIN_BCH);
    }

    #[test]
    fn manual_wins_when_address_says_nothing() {
        assert_eq!(resolve_live(COIN_BCH, "stratum+tcp://pool.example:3333", "legacyuser.rig", None, 0), COIN_BCH);
        assert_eq!(resolve_live(COIN_DGB, "stratum+tcp://pool.example:3333", "legacyuser.rig", None, 0), COIN_DGB);
    }

    #[test]
    fn auto_uses_host_then_coinbase_then_btc() {
        assert_eq!(resolve_live(COIN_AUTO, "stratum+tcp://bch.pool.example:3333", "legacy.rig", None, 0), COIN_BCH);
        let t = TemplateInfo { height: 982_600, tag: "ckpool /BCHN/".into(), total_sat: 312_500_000, witness_commit: false };
        assert_eq!(resolve_live(COIN_AUTO, "stratum+tcp://pool.example:3333", "legacy.rig", Some(&t), 0), COIN_BCH);
        let d = TemplateInfo { height: 24_830_000, tag: "".into(), total_sat: 0, witness_commit: false };
        assert_eq!(resolve_live(COIN_AUTO, "stratum+tcp://pool.example:3333", "legacy.rig", Some(&d), 1798806307), COIN_DGB);
        assert_eq!(resolve_live(COIN_AUTO, "stratum+tcp://pool.example:3333", "legacy.rig", None, 0), COIN_BTC);
        // address beats coinbase text
        assert_eq!(resolve_live(COIN_AUTO, "pool.example", "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4.w", Some(&t), 0), COIN_BTC);
    }

    #[test]
    fn network_hashrate_follows_coin_spacing() {
        let bch = network_hashrate(COIN_BCH, 519_520_789_963.0);
        assert!((bch / 1e18 - 3.72).abs() < 0.05, "{bch}");
        let dgb = network_hashrate(COIN_DGB, 1000.0);
        let btc = network_hashrate(COIN_BTC, 1000.0);
        assert!((dgb / btc - 40.0).abs() < 1e-6);
        assert_eq!(colour("BCH"), "#0AC18E");
        assert_eq!(colour("BTC"), "#F7931A");
        assert_eq!(colour("DGB"), "#0088FF");
    }
}
