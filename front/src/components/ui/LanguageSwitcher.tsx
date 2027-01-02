import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { changeLanguage } from '@/i18n/config';
import preferences from '@/services/preferences';

/** Язык интерфейса: у человека он один на всех устройствах. */
export function LanguageSwitcher() {
  const { i18n } = useTranslation();
  return (
    <div className="flex gap-1" data-testid="language-switcher">
      {['en', 'ru'].map((lang) => (
        <Button
          key={lang}
          variant={i18n.language === lang ? 'primary' : 'ghost'}
          aria-pressed={i18n.language === lang}
          size="sm"
          onClick={() => {
            changeLanguage(lang);
            preferences.set('lang', lang);
          }}
          data-testid={`lang-${lang}`}
        >
          {lang.toUpperCase()}
        </Button>
      ))}
    </div>
  );
}
