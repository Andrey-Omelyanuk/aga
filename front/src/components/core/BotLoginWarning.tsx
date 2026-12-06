import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import me from '@/services/me';
import { isBotKind } from '@/models/core';
import { BotIcon } from './UserName';

/** Предупреждение под шапкой: человек вошёл учёткой Keycloak с логином бота
 *  и работает под этим ботом — его сообщения идут от имени бота, а агент
 *  бота отвечает на то же имя. */
export const BotLoginWarning = observer(() => {
  const { t } = useTranslation();
  const user = me.user;
  if (!user || me.anonymous || !isBotKind(user.kind)) return null;
  return (
    <div
      role="alert"
      data-testid="bot-login-warning"
      className="flex items-center gap-1.5 border-b border-amber-500/30 bg-amber-500/10 px-3 py-1.5 text-sm text-amber-700 sm:px-5 dark:text-amber-300"
    >
      <BotIcon className="text-current" />
      {t('users.botLoginWarning', { name: user.name })}
    </div>
  );
});
