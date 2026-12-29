import { writeText } from '@tauri-apps/plugin-clipboard-manager';

/**
 * Copy text to the Windows clipboard via Tauri clipboard plugin,
 * falling back to Web Clipboard API and execCommand('copy').
 */
export async function copyText(text: string): Promise<void> {
  let lastErr: unknown = null;

  try {
    await writeText(text);
    return;
  } catch (err) {
    lastErr = err;
  }

  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return;
    }
  } catch (err) {
    lastErr = err;
  }

  try {
    const el = document.createElement('textarea');
    el.value = text;
    el.setAttribute('readonly', '');
    el.style.position = 'fixed';
    el.style.left = '-9999px';
    el.style.top = '0';
    el.style.opacity = '0';
    document.body.appendChild(el);
    el.select();
    el.setSelectionRange(0, text.length);
    const ok = document.execCommand('copy');
    document.body.removeChild(el);
    if (ok) return;
  } catch (err) {
    lastErr = err;
  }

  throw new Error(
    lastErr instanceof Error ? lastErr.message : String(lastErr ?? '无法写入系统剪贴板'),
  );
}
