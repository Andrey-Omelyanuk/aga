import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { changeLanguage } from '@/i18n/config';

/** Язык интерфейса; выбор переживает перезагрузку страницы. */
export function LanguageSwitcher() {
  const { i18n } = useTranslation();
  const [current, setCurrent] = useState(i18n.language);

  useEffect(() => {
    i18n.on('languageChanged', setCurrent);
    return () => i18n.off('languageChanged', setCurrent);
  }, [i18n]);

  return (
    <div className="flex gap-1" data-testid="language-switcher">
      {['en', 'ru'].map((lang) => (
        <Button
          key={lang}
          variant={current === lang ? 'primary' : 'ghost'}
          aria-pressed={current === lang}
          size="sm"
          onClick={() => changeLanguage(lang)}
          data-testid={`lang-${lang}`}
        >
          {lang.toUpperCase()}
        </Button>
      ))}
    </div>
  );
}
