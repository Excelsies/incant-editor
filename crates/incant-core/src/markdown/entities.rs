//! The named character references that are read; any other stays as it is written.

/// A name with zero bytes after it, and its character.
type Entry = ([u8; 8], u16);

/// Names are stored in place, which takes a fraction of the room that references to them do.
const fn n(name: &str, character: u16) -> Entry {
    let (mut padded, mut i) = ([0; 8], 0);
    while i < name.len() {
        padded[i] = name.as_bytes()[i];
        i += 1;
    }
    (padded, character)
}

/// The character with this name.
pub(super) fn named(name: &str) -> Option<char> {
    let mut padded = [0; 8];
    padded.get_mut(..name.len())?.copy_from_slice(name.as_bytes());
    let found = NAMES.binary_search_by(|(known, _)| known.cmp(&padded)).ok()?;
    char::from_u32(u32::from(NAMES[found].1))
}

/// Sorted by name.
#[rustfmt::skip]
static NAMES: [Entry; 284] = [
    n("AElig", 0xC6), n("Aacute", 0xC1), n("Acirc", 0xC2), n("Agrave", 0xC0), n("Alpha", 0x391), n("Aring", 0xC5),
    n("Atilde", 0xC3), n("Auml", 0xC4), n("Beta", 0x392), n("Ccedil", 0xC7), n("Chi", 0x3A7), n("Dagger", 0x2021),
    n("Delta", 0x394), n("ETH", 0xD0), n("Eacute", 0xC9), n("Ecirc", 0xCA), n("Egrave", 0xC8), n("Epsilon", 0x395),
    n("Eta", 0x397), n("Euml", 0xCB), n("Gamma", 0x393), n("Hat", 0x5E), n("Iacute", 0xCD), n("Icirc", 0xCE),
    n("Igrave", 0xCC), n("Iota", 0x399), n("Iuml", 0xCF), n("Kappa", 0x39A), n("Lambda", 0x39B), n("Mu", 0x39C),
    n("Ntilde", 0xD1), n("Nu", 0x39D), n("OElig", 0x152), n("Oacute", 0xD3), n("Ocirc", 0xD4), n("Ograve", 0xD2),
    n("Omega", 0x3A9), n("Omicron", 0x39F), n("Oslash", 0xD8), n("Otilde", 0xD5), n("Ouml", 0xD6), n("Phi", 0x3A6),
    n("Pi", 0x3A0), n("Prime", 0x2033), n("Psi", 0x3A8), n("Rho", 0x3A1), n("Scaron", 0x160), n("Sigma", 0x3A3),
    n("THORN", 0xDE), n("Tau", 0x3A4), n("Theta", 0x398), n("Uacute", 0xDA), n("Ucirc", 0xDB), n("Ugrave", 0xD9),
    n("Upsilon", 0x3A5), n("Uuml", 0xDC), n("Xi", 0x39E), n("Yacute", 0xDD), n("Yuml", 0x178), n("Zeta", 0x396),
    n("aacute", 0xE1), n("acirc", 0xE2), n("acute", 0xB4), n("aelig", 0xE6), n("agrave", 0xE0), n("alefsym", 0x2135),
    n("alpha", 0x3B1), n("amp", 0x26), n("and", 0x2227), n("ang", 0x2220), n("apos", 0x27), n("aring", 0xE5), n("ast", 0x2A),
    n("asymp", 0x2248), n("atilde", 0xE3), n("auml", 0xE4), n("bdquo", 0x201E), n("beta", 0x3B2), n("brvbar", 0xA6),
    n("bsol", 0x5C), n("bull", 0x2022), n("cap", 0x2229), n("ccedil", 0xE7), n("cedil", 0xB8), n("cent", 0xA2),
    n("check", 0x2713), n("chi", 0x3C7), n("circ", 0x2C6), n("clubs", 0x2663), n("colon", 0x3A), n("comma", 0x2C),
    n("commat", 0x40), n("cong", 0x2245), n("copy", 0xA9), n("crarr", 0x21B5), n("cross", 0x2717), n("cup", 0x222A),
    n("curren", 0xA4), n("dArr", 0x21D3), n("dagger", 0x2020), n("darr", 0x2193), n("deg", 0xB0), n("delta", 0x3B4),
    n("diams", 0x2666), n("divide", 0xF7), n("dollar", 0x24), n("eacute", 0xE9), n("ecirc", 0xEA), n("egrave", 0xE8),
    n("empty", 0x2205), n("emsp", 0x2003), n("ensp", 0x2002), n("epsilon", 0x3B5), n("equals", 0x3D), n("equiv", 0x2261),
    n("eta", 0x3B7), n("eth", 0xF0), n("euml", 0xEB), n("euro", 0x20AC), n("excl", 0x21), n("exist", 0x2203),
    n("fnof", 0x192), n("forall", 0x2200), n("frac12", 0xBD), n("frac14", 0xBC), n("frac34", 0xBE), n("frasl", 0x2044),
    n("gamma", 0x3B3), n("ge", 0x2265), n("grave", 0x60), n("gt", 0x3E), n("hArr", 0x21D4), n("harr", 0x2194),
    n("hearts", 0x2665), n("hellip", 0x2026), n("hyphen", 0x2010), n("iacute", 0xED), n("icirc", 0xEE), n("iexcl", 0xA1),
    n("igrave", 0xEC), n("image", 0x2111), n("infin", 0x221E), n("int", 0x222B), n("iota", 0x3B9), n("iquest", 0xBF),
    n("isin", 0x2208), n("iuml", 0xEF), n("kappa", 0x3BA), n("lArr", 0x21D0), n("lambda", 0x3BB), n("lang", 0x2329),
    n("laquo", 0xAB), n("larr", 0x2190), n("lbrack", 0x5B), n("lceil", 0x2308), n("lcub", 0x7B), n("ldquo", 0x201C),
    n("le", 0x2264), n("lfloor", 0x230A), n("lowast", 0x2217), n("lowbar", 0x5F), n("loz", 0x25CA), n("lpar", 0x28),
    n("lrm", 0x200E), n("lsaquo", 0x2039), n("lsquo", 0x2018), n("lt", 0x3C), n("macr", 0xAF), n("mdash", 0x2014),
    n("micro", 0xB5), n("middot", 0xB7), n("minus", 0x2212), n("mu", 0x3BC), n("nabla", 0x2207), n("nbsp", 0xA0),
    n("ndash", 0x2013), n("ne", 0x2260), n("ni", 0x220B), n("not", 0xAC), n("notin", 0x2209), n("nsub", 0x2284),
    n("ntilde", 0xF1), n("nu", 0x3BD), n("num", 0x23), n("oacute", 0xF3), n("ocirc", 0xF4), n("oelig", 0x153),
    n("ograve", 0xF2), n("oline", 0x203E), n("omega", 0x3C9), n("omicron", 0x3BF), n("oplus", 0x2295), n("or", 0x2228),
    n("ordf", 0xAA), n("ordm", 0xBA), n("oslash", 0xF8), n("otilde", 0xF5), n("otimes", 0x2297), n("ouml", 0xF6),
    n("para", 0xB6), n("part", 0x2202), n("percnt", 0x25), n("period", 0x2E), n("permil", 0x2030), n("perp", 0x22A5),
    n("phi", 0x3C6), n("pi", 0x3C0), n("piv", 0x3D6), n("plus", 0x2B), n("plusmn", 0xB1), n("pound", 0xA3),
    n("prime", 0x2032), n("prod", 0x220F), n("prop", 0x221D), n("psi", 0x3C8), n("quest", 0x3F), n("quot", 0x22),
    n("rArr", 0x21D2), n("radic", 0x221A), n("rang", 0x232A), n("raquo", 0xBB), n("rarr", 0x2192), n("rbrack", 0x5D),
    n("rceil", 0x2309), n("rcub", 0x7D), n("rdquo", 0x201D), n("real", 0x211C), n("reg", 0xAE), n("rfloor", 0x230B),
    n("rho", 0x3C1), n("rlm", 0x200F), n("rpar", 0x29), n("rsaquo", 0x203A), n("rsquo", 0x2019), n("sbquo", 0x201A),
    n("scaron", 0x161), n("sdot", 0x22C5), n("sect", 0xA7), n("semi", 0x3B), n("shy", 0xAD), n("sigma", 0x3C3),
    n("sigmaf", 0x3C2), n("sim", 0x223C), n("sol", 0x2F), n("spades", 0x2660), n("star", 0x2606), n("starf", 0x2605),
    n("sub", 0x2282), n("sube", 0x2286), n("sum", 0x2211), n("sup", 0x2283), n("sup1", 0xB9), n("sup2", 0xB2),
    n("sup3", 0xB3), n("supe", 0x2287), n("szlig", 0xDF), n("tau", 0x3C4), n("there4", 0x2234), n("theta", 0x3B8),
    n("thetasym", 0x3D1), n("thinsp", 0x2009), n("thorn", 0xFE), n("tilde", 0x2DC), n("times", 0xD7), n("trade", 0x2122),
    n("uArr", 0x21D1), n("uacute", 0xFA), n("uarr", 0x2191), n("ucirc", 0xFB), n("ugrave", 0xF9), n("uml", 0xA8),
    n("upsih", 0x3D2), n("upsilon", 0x3C5), n("uuml", 0xFC), n("verbar", 0x7C), n("vert", 0x7C), n("weierp", 0x2118),
    n("xi", 0x3BE), n("yacute", 0xFD), n("yen", 0xA5), n("yuml", 0xFF), n("zeta", 0x3B6), n("zwj", 0x200D),
    n("zwnj", 0x200C),
];

#[cfg(test)]
mod tests {
    #[test]
    fn every_name_is_found() {
        for (name, character) in &super::NAMES {
            let name = std::str::from_utf8(name).unwrap().trim_end_matches('\0');
            assert_eq!(super::named(name), char::from_u32(u32::from(*character)), "{name}");
        }
        assert_eq!((super::named("nope"), super::named("tooManyLetters")), (None, None));
    }
}
