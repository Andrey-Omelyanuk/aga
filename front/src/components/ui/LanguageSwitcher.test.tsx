import { expect, it, vi } from 'vitest';
import { I18nextProvider } from 'react-i18next';
import { LanguageSwitcher } from './LanguageSwitcher';
import i18n from '@/i18n/config';
import preferences from '@/services/preferences';
import { button, press, render } from '@/test/render';

vi.mock('@/services/http', () => ({ default: {} }));

// Настоящий react-i18next вместо общей заглушки: переключатель обязан
// перерисоваться сам, когда язык сменился.
vi.unmock('react-i18next');

it.each([
  ['ru', 'en'],
  ['en', 'ru'],
])('язык переключается с %s на %s, отмечен выбранный, выбор запоминается', async (from, to) => {
  await i18n.changeLanguage(from);
  const { container } = render(
    <I18nextProvider i18n={i18n}>
      <LanguageSwitcher />
    </I18nextProvider>,
  );
  const pressed = () =>
    ['en', 'ru'].filter((l) => button(container, l.toUpperCase())!.getAttribute('aria-pressed') === 'true');
  expect(pressed()).toEqual([from]);
  await press(container, to.toUpperCase());
  expect(pressed()).toEqual([to]);
  expect(localStorage.getItem('aga_lang')).toBe(to);
  // У человека язык один на всех устройствах.
  expect(preferences.get('lang')).toBe(to);
});
