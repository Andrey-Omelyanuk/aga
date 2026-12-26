import { expect, it } from 'vitest';
import en from '@/i18n/locales/en.json';
import ru from '@/i18n/locales/ru.json';
import { render } from '@/test/render';
import ConfigHelpPage from './configHelp';

it('справка показывает все свои темы из переводов — ни одна не забыта', () => {
  const text = render(<ConfigHelpPage />).container.textContent;
  for (const key of Object.keys(ru.help)) expect(text).toContain(`help.${key}`);
  expect(Object.keys(en.help)).toEqual(Object.keys(ru.help));
});

it('справка объясняет, как посмотреть и принять работу, без слов о ветках и станциях', () => {
  const text = render(<ConfigHelpPage />).container.textContent;
  expect(text).toContain('help.result');
  expect(ru.help.result).toContain('@имя покажи');
  expect(ru.help.result).toContain('@имя принимаем');
  expect(ru.help.resultTitle + ru.help.result).not.toMatch(/ветк|станци|spaces|git/i);
  expect(en.help.result).toContain('@name show it');
  expect(en.help.result).toContain('@name accept it');
  expect(en.help.resultTitle + en.help.result).not.toMatch(/branch|station|spaces|git/i);
});
