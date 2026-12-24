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
