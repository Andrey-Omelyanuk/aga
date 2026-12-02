import { SshKeyPanel } from '@/components/settings/SshKeyPanel';
import { getSshKey } from '@/services/settings';
import { useObject } from '@/utils/mobx';
import { useTranslation } from 'react-i18next';

const ConfigEnvPage = () => {
  const { t } = useTranslation();
  const [info, loading] = useObject(getSshKey);

  if (loading) {
    return <div className="p-10 text-muted-foreground">{t('common.loading')}</div>;
  }

  return (
    <div className="max-w-2xl">
      {info && <SshKeyPanel info={info} />}
    </div>
  );
};

export default ConfigEnvPage;