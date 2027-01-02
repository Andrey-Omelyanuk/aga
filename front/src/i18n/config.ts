import i18n from 'i18next';
import { initReactI18next } from 'react-i18next';

import en from './locales/en.json';
import ru from './locales/ru.json';

const STORAGE_KEY = 'aga_lang';

const savedLang = localStorage.getItem(STORAGE_KEY);
const defaultLang = savedLang || 'ru';

i18n
  .use(initReactI18next)
  .init({
    resources: {
      en: { translation: en },
      ru: { translation: ru },
    },
    lng: defaultLang,
    fallbackLng: 'en',
    interpolation: {
      escapeValue: false,
    },
  });

/** Сменить язык. Браузер помнит его для страницы входа и первой отрисовки, пока не
 *  известно, чей это язык; сам выбор — в настройках человека (`services/preferences`). */
export const changeLanguage = (lang: string) => {
  i18n.changeLanguage(lang);
  localStorage.setItem(STORAGE_KEY, lang);
};

export default i18n;
