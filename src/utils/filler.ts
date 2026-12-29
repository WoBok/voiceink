import type { AppConfig, SegmentRecord } from '../types/ipc';
import { wordsFromText } from './format';

export interface FillerOptions {
  on: boolean;
  modal: boolean;
  stutter: boolean;
  phrase: boolean;
  customWords: string[];
  customRules: string;
}

export interface CleanResult {
  text: string;
  removed: number;
}

const STUTTER_CHARS = ['它', '他', '她', '我', '你', '这', '那', '老', '就'];
const STUTTER_PHRASES = [
  '这个', '那个', '就是', '有一个', '几个', '来做', '进行', '一种',
  '能够', '非常', '对应', '完成', '它的', '我们', '这里边', '实际上',
];

function escapeRegExp(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

export function fillerOptionsFromConfig(cfg: AppConfig): FillerOptions {
  return {
    on: Boolean(cfg.fillerOn),
    modal: Boolean(cfg.fillerTiers?.modal),
    stutter: Boolean(cfg.fillerTiers?.stutter),
    phrase: Boolean(cfg.fillerTiers?.phrase),
    customWords: wordsFromText(cfg.fillerWords || ''),
    customRules: cfg.fillerRules || '',
  };
}

export function parseHotRules(raw: string): Array<[RegExp, string]> {
  const out: Array<[RegExp, string]> = [];
  for (const line of (raw || '').split(/\r?\n/)) {
    const t = line.trim();
    if (!t || t.startsWith('#')) continue;
    const sep = t.indexOf(' = ');
    if (sep === -1) continue;
    const lhs = t.slice(0, sep).trim();
    if (!lhs) continue;
    const rhs = t
      .slice(sep + 3)
      .replace(/\\([1-9])/g, '$$$1')
      .replace(/\\s/g, ' ');
    try {
      out.push([new RegExp(lhs, 'g'), rhs]);
    } catch {
      // ignore invalid regex while typing
    }
  }
  return out;
}

export function cleanSentence(raw: string, opts: FillerOptions): CleanResult {
  if (!opts.on || !raw) {
    return { text: raw, removed: 0 };
  }
  let s = raw;
  let removed = 0;

  const sub = (re: RegExp, rep: string) => {
    s = s.replace(re, (...args: unknown[]) => {
      removed += 1;
      return rep.replace(/\$(\d)/g, (_, n: string) => String(args[Number(n)] ?? ''));
    });
  };

  if (opts.modal) {
    if (/^[呃额嗯哎唉诶啊哦唔呐哈]+[，,。！？!?.…\s]*$/.test(s.trim())) {
      return { text: '', removed: 1 };
    }
    sub(/([，。！？；,;!? \n])\s*[呃额嗯哎唉诶唔呐]+\s*[，,、]?/g, '$1');
    sub(/^[呃额嗯哎唉诶唔呐]+\s*[，,、。！？]?/g, '');
    sub(/呃+[，,、]?/g, '');
    let prev = '';
    while (prev !== s) {
      prev = s;
      sub(/(^|[，。！？；,\s])额+([，,、。！？\s]|$)/g, '$1$2');
    }
    sub(/\b(?:um+|uh+|erm+|hmm+)\b[,\s]*/gi, '');
  }

  if (opts.phrase) {
    sub(/([，。！？；,\n])\s*(?:就是说吧?|怎么说呢?|那什么|然后呢)\s*[，,。！？]?/g, '$1');
    sub(/^(?:就是说吧?|怎么说呢?|那什么|然后呢)\s*[，,。！？]?/g, '');
    sub(/，\s*(?:那个|这个)\s*，/g, '，');
    sub(/^(?:那个|这个)\s*，/g, '');
  }

  for (const w of opts.customWords) {
    if (!w) continue;
    const W = escapeRegExp(w);
    sub(new RegExp(`[，,]?\\s*${W}\\s*[？?]`, 'g'), '。');
    sub(new RegExp(`([，。！？；,\\n])\\s*${W}\\s*[，,、]?`, 'g'), '$1');
    sub(new RegExp(`^${W}\\s*[，,。！？?、]?`, 'g'), '');
    sub(new RegExp(`\\s*${W}\\s*$`, 'g'), '');
  }

  if (opts.stutter) {
    for (const ch of STUTTER_CHARS) {
      const esc = escapeRegExp(ch);
      sub(new RegExp(`${esc}{2,}`, 'g'), ch);
    }
    for (const phrase of STUTTER_PHRASES) {
      const esc = escapeRegExp(phrase);
      sub(new RegExp(`${esc}(?:[，,、。]?\\s*${esc})+`, 'g'), phrase);
    }
  }

  for (const [re, rhs] of parseHotRules(opts.customRules)) {
    s = s.replace(re, (...args: unknown[]) => {
      removed += 1;
      return rhs.replace(/\$(\d)/g, (_, n: string) => String(args[Number(n)] ?? ''));
    });
  }

  s = s
    .replace(/^[，,、；;：:\s]+/, '')
    .replace(/[，,、]{2,}/g, '，')
    .replace(/。{2,}/g, '。')
    .replace(/([。！？!?])[，,、]+/g, '$1')
    .replace(/[，,、]+([。！？!?])/g, '$1')
    .replace(/ {2,}/g, ' ')
    .trim();

  if (opts.modal && /^[a-z]/.test(s) && /^(?:um|uh|erm|hmm)\b/i.test(raw.trim())) {
    s = s[0].toUpperCase() + s.slice(1);
  }

  return { text: s, removed };
}

export function computeTaskFilterStats(
  segments: SegmentRecord[],
  opts: FillerOptions,
): { removed: number; rawChars: number; cleanChars: number } {
  let removed = 0;
  let rawChars = 0;
  let cleanChars = 0;
  for (const seg of segments) {
    rawChars += [...seg.editedText.replace(/\s/g, '')].length;
    const res = cleanSentence(seg.editedText, opts);
    removed += res.removed;
    cleanChars += [...res.text.replace(/\s/g, '')].length;
  }
  return { removed, rawChars, cleanChars };
}
