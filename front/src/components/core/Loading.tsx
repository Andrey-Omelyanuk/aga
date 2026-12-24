import { useTranslation } from 'react-i18next';

/** Вместо страницы, пока она загружается. */
export const Loading = () => {
  const { t } = useTranslation();
  return <div className="p-10 text-muted-foreground">{t('common.loading')}</div>;
};
