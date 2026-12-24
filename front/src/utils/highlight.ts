// Берём common-набор highlight.js (а не полный ~1 МБ); dockerfile и protobuf,
// которых в нём нет, регистрируем отдельно.
import hljs from 'highlight.js/lib/common';
import dockerfile from 'highlight.js/lib/languages/dockerfile';
import protobuf from 'highlight.js/lib/languages/protobuf';

hljs.registerLanguage('dockerfile', dockerfile);
hljs.registerLanguage('protobuf', protobuf);
hljs.registerAliases('htm', { languageName: 'xml' });

/** Содержимое файла как HTML с токенами. Язык — по расширению: highlight.js знает
 *  их как псевдонимы языков; неизвестное — просто экранированный текст. */
export function highlightText(code: string, path: string): string {
  const ext = path.split('.').at(-1)!.toLowerCase();
  return hljs.highlight(code, { language: hljs.getLanguage(ext) ? ext : 'plaintext' }).value;
}
