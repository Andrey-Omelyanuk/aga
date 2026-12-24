import { useTranslation } from 'react-i18next';

const NotFoundPage = () => {
  const { t } = useTranslation();
  return (
    <div className="flex h-dvh flex-col items-center justify-center gap-2 text-muted-foreground">
      <div className="text-5xl">404</div>
      <div>{t('common.notFound')}</div>
    </div>
  );
};

export default NotFoundPage;
