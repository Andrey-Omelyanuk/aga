import { useTranslation } from 'react-i18next';
import { useState, useEffect } from 'react';
import { Button } from '@/components/ui/button';

/**
 * Language switcher component for toggling between English and Russian.
 * Persists language choice in localStorage and provides visual feedback
 * for the currently active language.
 */
export function LanguageSwitcher() {
  const { i18n } = useTranslation();
  const [currentLang, setCurrentLang] = useState(i18n.language);

  useEffect(() => {
    const handleLanguageChanged = (lng: string) => {
      setCurrentLang(lng);
    };
    
    i18n.on('languageChanged', handleLanguageChanged);
    
    return () => {
      i18n.off('languageChanged', handleLanguageChanged);
    };
  }, [i18n]);

  const handleLanguageChange = (lang: string) => {
    i18n.changeLanguage(lang);
    localStorage.setItem('aga_lang', lang);
  };

  return (
    <div className="flex gap-1" data-testid="language-switcher">
      <Button
        variant={currentLang === 'en' ? 'primary' : 'ghost'}
        aria-pressed={currentLang === 'en'}
        size="sm"
        onClick={() => handleLanguageChange('en')}
        className="px-3"
        data-testid="lang-en"
      >
        EN
      </Button>
      <Button
        variant={currentLang === 'ru' ? 'primary' : 'ghost'}
        aria-pressed={currentLang === 'ru'}
        size="sm"
        onClick={() => handleLanguageChange('ru')}
        className="px-3"
        data-testid="lang-ru"
      >
        RU
      </Button>
    </div>
  );
}
