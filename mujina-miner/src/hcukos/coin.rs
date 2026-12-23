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
