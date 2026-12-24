import { describe, expect, it } from 'vitest';
import { highlightText } from '@/utils/highlight';

describe('highlightText', () => {
  it.each([
    ['src/main.rs', 'fn main() {}'],
    ['App.tsx', 'const a = 1;'],
    ['Cargo.toml', '[package]'],
    ['index.htm', '<b>x</b>'],
    ['api.proto', 'message A {}'],
    ['Main.RS', 'fn main() {}'],
  ])('язык — по расширению, регистр не важен: %s', (path, code) => {
    expect(highlightText(code, path)).toContain('<span class="hljs-');
  });

  it('HTML-символы внутри подсвеченного кода экранированы', () => {
    const html = highlightText('const s = "<b>";', 'a.js');
    expect(html).not.toContain('<b>');
    expect(html).toContain('&lt;b&gt;');
  });

  it.each(['notes.txt', 'file.unknownext', 'README'])('без известного языка — экранированный текст: %s', (path) => {
    expect(highlightText('<div>fn "x&y"</div>', path)).toBe('&lt;div&gt;fn &quot;x&amp;y&quot;&lt;/div&gt;');
  });
});
