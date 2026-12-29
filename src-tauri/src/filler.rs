use crate::config::{parse_hotwords, AppConfig};
use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct FillerOptions {
    pub on: bool,
    pub modal: bool,
    pub stutter: bool,
    pub phrase: bool,
    pub custom_words: Vec<String>,
    pub custom_rules: String,
}

impl Default for FillerOptions {
    fn default() -> Self {
        Self {
            on: false,
            modal: true,
            stutter: true,
            phrase: false,
            custom_words: Vec::new(),
            custom_rules: String::new(),
        }
    }
}

impl FillerOptions {
    pub fn from_config(cfg: &AppConfig) -> Self {
        Self {
            on: cfg.filler_on,
            modal: cfg.filler_tiers.modal,
            stutter: cfg.filler_tiers.stutter,
            phrase: cfg.filler_tiers.phrase,
            custom_words: parse_hotwords(&cfg.filler_words),
            custom_rules: cfg.filler_rules.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanResult {
    pub text: String,
    pub removed: usize,
}

const STUTTER_CHARS: &[char] = &['它', '他', '她', '我', '你', '这', '那', '老', '就'];
const STUTTER_PHRASES: &[&str] = &[
    "这个", "那个", "就是", "有一个", "几个", "来做", "进行", "一种", "能够", "非常", "对应",
    "完成", "它的", "我们", "这里边", "实际上",
];

fn count_and_replace(input: &str, re: &Regex, rep: &str) -> (String, usize) {
    let count = re.find_iter(input).count();
    if count == 0 {
        return (input.to_string(), 0);
    }
    (re.replace_all(input, rep).into_owned(), count)
}

fn convert_rhs_capture_syntax(rhs: &str) -> String {
    static CAP_RE: OnceLock<Regex> = OnceLock::new();
    let cap_re = CAP_RE.get_or_init(|| Regex::new(r"\\([1-9])").unwrap());
    let with_caps = cap_re.replace_all(rhs, "$${${1}}");
    with_caps.replace("\\s", " ")
}

pub fn validate_hot_rules(raw: &str) -> Result<(), (usize, String)> {
    for (i, line) in raw.lines().enumerate() {
        let line_no = i + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some(sep) = trimmed.find(" = ") else {
            return Err((line_no, "缺少分隔符「 = 」，格式应为：查找模式 = 替换结果".to_string()));
        };
        let lhs = trimmed[..sep].trim();
        if lhs.is_empty() {
            return Err((line_no, "等号左侧的查找模式不能为空".to_string()));
        }
        if let Err(err) = regex::RegexBuilder::new(lhs).size_limit(1 << 20).build() {
            return Err((line_no, format!("正则表达式无效: {}", err)));
        }
    }
    Ok(())
}

pub fn parse_hot_rules(raw: &str) -> Vec<(Regex, String)> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some(sep) = trimmed.find(" = ") else {
            continue;
        };
        let lhs = trimmed[..sep].trim();
        if lhs.is_empty() {
            continue;
        }
        let rhs = convert_rhs_capture_syntax(&trimmed[sep + 3..]);
        if let Ok(re) = Regex::new(lhs) {
            out.push((re, rhs));
        }
    }
    out
}

pub fn clean_sentence(raw: &str, opts: &FillerOptions) -> CleanResult {
    if !opts.on || raw.is_empty() {
        return CleanResult {
            text: raw.to_string(),
            removed: 0,
        };
    }

    static PURE_FILLER: OnceLock<Regex> = OnceLock::new();
    static MODAL_BOUNDED: OnceLock<Regex> = OnceLock::new();
    static MODAL_START: OnceLock<Regex> = OnceLock::new();
    static MODAL_ER: OnceLock<Regex> = OnceLock::new();
    static MODAL_E: OnceLock<Regex> = OnceLock::new();
    static MODAL_EN: OnceLock<Regex> = OnceLock::new();
    static MODAL_EN_START: OnceLock<Regex> = OnceLock::new();

    static PHRASE_BOUNDED: OnceLock<Regex> = OnceLock::new();
    static PHRASE_START: OnceLock<Regex> = OnceLock::new();
    static PHRASE_DEM_MID: OnceLock<Regex> = OnceLock::new();
    static PHRASE_DEM_START: OnceLock<Regex> = OnceLock::new();

    static STUTTER_CHAR_RES: OnceLock<Vec<(Regex, String)>> = OnceLock::new();
    static STUTTER_PHRASE_RES: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();

    static HEAL_LEAD: OnceLock<Regex> = OnceLock::new();
    static HEAL_COMMA: OnceLock<Regex> = OnceLock::new();
    static HEAL_PERIOD: OnceLock<Regex> = OnceLock::new();
    static HEAL_AFTER_END: OnceLock<Regex> = OnceLock::new();
    static HEAL_BEFORE_END: OnceLock<Regex> = OnceLock::new();
    static HEAL_SPACES: OnceLock<Regex> = OnceLock::new();

    let mut s = raw.to_string();
    let mut removed = 0usize;

    // A. Tone fillers
    if opts.modal {
        let pure_re = PURE_FILLER
            .get_or_init(|| Regex::new(r"^[呃额嗯哎唉诶啊哦唔呐哈]+[，,。！？!?.…\s]*$").unwrap());
        if pure_re.is_match(s.trim()) {
            return CleanResult {
                text: String::new(),
                removed: 1,
            };
        }

        let r1 = MODAL_BOUNDED.get_or_init(|| {
            Regex::new(r"([，。！？；,;!\?\n])\s*[呃额嗯哎唉诶唔呐]+\s*[，,、]?").unwrap()
        });
        let (ns, c) = count_and_replace(&s, r1, "${1}");
        s = ns;
        removed += c;

        let r2 = MODAL_START
            .get_or_init(|| Regex::new(r"^[呃额嗯哎唉诶唔呐]+\s*[，,、。！？]?").unwrap());
        let (ns, c) = count_and_replace(&s, r2, "");
        s = ns;
        removed += c;

        let r3 = MODAL_ER.get_or_init(|| Regex::new(r"呃+[，,、]?").unwrap());
        let (ns, c) = count_and_replace(&s, r3, "");
        s = ns;
        removed += c;

        // Safe standalone 额 without lookahead (never harms 额度/金额/额头)
        let r4 = MODAL_E
            .get_or_init(|| Regex::new(r"(^|[，。！？；,\s])额+([，,、。！？\s]|$)").unwrap());
        loop {
            let (ns, c) = count_and_replace(&s, r4, "${1}${2}");
            s = ns;
            removed += c;
            if c == 0 {
                break;
            }
        }

        let r5 =
            MODAL_EN.get_or_init(|| Regex::new(r"(?i)\b(?:um+|uh+|erm+|hmm+)\b[,\s]*").unwrap());
        let (ns, c) = count_and_replace(&s, r5, "");
        s = ns;
        removed += c;
    }

    // B. Optional spoken phrases (strictly punctuation-bounded or sentence start)
    if opts.phrase {
        let p1 = PHRASE_BOUNDED.get_or_init(|| {
            Regex::new(r"([，。！？；,\n])\s*(?:就是说吧?|怎么说呢?|那什么|然后呢)\s*[，,。！？]?")
                .unwrap()
        });
        let (ns, c) = count_and_replace(&s, p1, "${1}");
        s = ns;
        removed += c;

        let p2 = PHRASE_START
            .get_or_init(|| Regex::new(r"^(?:就是说吧?|怎么说呢?|那什么|然后呢)\s*[，,。！？]?").unwrap());
        let (ns, c) = count_and_replace(&s, p2, "");
        s = ns;
        removed += c;

        let p3 = PHRASE_DEM_MID.get_or_init(|| Regex::new(r"，\s*(?:那个|这个)\s*，").unwrap());
        let (ns, c) = count_and_replace(&s, p3, "，");
        s = ns;
        removed += c;

        let p4 = PHRASE_DEM_START.get_or_init(|| Regex::new(r"^(?:那个|这个)\s*，").unwrap());
        let (ns, c) = count_and_replace(&s, p4, "");
        s = ns;
        removed += c;
    }

    // C. Custom verbal tics (e.g. 对吧)
    for w in &opts.custom_words {
        let trimmed = w.trim();
        if trimmed.is_empty() {
            continue;
        }
        let escaped = regex::escape(trimmed);
        if let Ok(re_q) = Regex::new(&format!(r"[，,]?\s*{}\s*[？?]", escaped)) {
            let (ns, c) = count_and_replace(&s, &re_q, "。");
            s = ns;
            removed += c;
        }
        if let Ok(re_mid) = Regex::new(&format!(r"([，。！？；,\n])\s*{}\s*[，,、]?", escaped)) {
            let (ns, c) = count_and_replace(&s, &re_mid, "${1}");
            s = ns;
            removed += c;
        }
        if let Ok(re_start) = Regex::new(&format!(r"^{}\s*[，,。！？?、]?", escaped)) {
            let (ns, c) = count_and_replace(&s, &re_start, "");
            s = ns;
            removed += c;
        }
        if let Ok(re_end) = Regex::new(&format!(r"\s*{}\s*$", escaped)) {
            let (ns, c) = count_and_replace(&s, &re_end, "");
            s = ns;
            removed += c;
        }
    }

    // D. Whitelisted stutter deduplication (no backreferences, never harms 慢慢/一层一层)
    if opts.stutter {
        let char_res = STUTTER_CHAR_RES.get_or_init(|| {
            STUTTER_CHARS
                .iter()
                .map(|c| {
                    let re = Regex::new(&format!("{}{{2,}}", regex::escape(&c.to_string()))).unwrap();
                    (re, c.to_string())
                })
                .collect()
        });
        for (re, rep) in char_res {
            let (ns, c) = count_and_replace(&s, re, rep);
            s = ns;
            removed += c;
        }

        let phrase_res = STUTTER_PHRASE_RES.get_or_init(|| {
            STUTTER_PHRASES
                .iter()
                .map(|p| {
                    let esc = regex::escape(p);
                    let re = Regex::new(&format!("{}(?:[，,、。]?\\s*{})+", esc, esc)).unwrap();
                    (re, *p)
                })
                .collect()
        });
        for (re, rep) in phrase_res {
            let (ns, c) = count_and_replace(&s, re, rep);
            s = ns;
            removed += c;
        }
    }

    // E. Custom hot-rule regex replacements
    for (re, rhs) in parse_hot_rules(&opts.custom_rules) {
        let (ns, c) = count_and_replace(&s, &re, rhs.as_str());
        s = ns;
        removed += c;
    }

    // F. Punctuation self-healing
    let h1 = HEAL_LEAD.get_or_init(|| Regex::new(r"^[，,、；;：:\s]+").unwrap());
    s = h1.replace_all(&s, "").into_owned();
    let h2 = HEAL_COMMA.get_or_init(|| Regex::new(r"[，,、]{2,}").unwrap());
    s = h2.replace_all(&s, "，").into_owned();
    let h3 = HEAL_PERIOD.get_or_init(|| Regex::new(r"。{2,}").unwrap());
    s = h3.replace_all(&s, "。").into_owned();
    let h4 = HEAL_AFTER_END.get_or_init(|| Regex::new(r"([。！？!?])[，,、]+").unwrap());
    s = h4.replace_all(&s, "${1}").into_owned();
    let h5 = HEAL_BEFORE_END.get_or_init(|| Regex::new(r"[，,、]+([。！？!?])").unwrap());
    s = h5.replace_all(&s, "${1}").into_owned();
    let h6 = HEAL_SPACES.get_or_init(|| Regex::new(r" {2,}").unwrap());
    s = h6.replace_all(&s, " ").trim().to_string();

    if opts.modal {
        let en_start = MODAL_EN_START
            .get_or_init(|| Regex::new(r"(?i)^(?:um|uh|erm|hmm)\b").unwrap());
        if en_start.is_match(raw.trim()) {
            let mut chars = s.chars();
            if let Some(first) = chars.next() {
                if first.is_ascii_lowercase() {
                    s = format!("{}{}", first.to_ascii_uppercase(), chars.as_str());
                }
            }
        }
    }

    CleanResult { text: s, removed }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_color_lecture_and_custom_rules() {
        let opts = FillerOptions {
            on: true,
            modal: true,
            stutter: true,
            phrase: false,
            custom_words: vec!["对吧".to_string()],
            custom_rules: "# 注释\n马提斯 = 马蒂斯\n色制|设置 = 色质\n([，。！？])其实吧[，]? = \\1"
                .to_string(),
        };
        let input = "这几组色相，我觉得值得我们呃关注和记住，对吧？它它它也有一个那个对应点，哎，马提斯的色制和设置，其实吧，很有几个几个标准。";
        let res = clean_sentence(input, &opts);
        assert_eq!(
            res.text,
            "这几组色相，我觉得值得我们关注和记住。它也有一个那个对应点，马蒂斯的色质和色质，很有几个标准。"
        );
        assert!(res.removed >= 7);
    }

    #[test]
    fn preserves_normal_words_and_reduplications() {
        let opts = FillerOptions {
            on: true,
            modal: true,
            stutter: true,
            phrase: false,
            custom_words: vec![],
            custom_rules: String::new(),
        };
        let input = "我们慢慢画，一层一层叠加额度与金额，调整那个色相。";
        let res = clean_sentence(input, &opts);
        assert_eq!(res.text, input);
        assert_eq!(res.removed, 0);
    }

    #[test]
    fn validate_hot_rules_accepts_valid_and_rejects_bad_regex() {
        assert!(validate_hot_rules("# comment\n马提斯 = 马蒂斯\n色制|设置 = 色质\n").is_ok());
        let err_sep = validate_hot_rules("无等号规则").unwrap_err();
        assert_eq!(err_sep.0, 1);
        let err_re = validate_hot_rules("正常 = 结果\n[未闭合 = x").unwrap_err();
        assert_eq!(err_re.0, 2);
    }

    #[test]
    fn english_filler_and_capitalization() {
        let opts = FillerOptions {
            on: true,
            modal: true,
            stutter: true,
            phrase: false,
            custom_words: vec![],
            custom_rules: String::new(),
        };
        let res = clean_sentence("Um, today we test uh shaders.", &opts);
        assert_eq!(res.text, "Today we test shaders.");
    }
}
