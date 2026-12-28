import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Link } from 'react-router-dom';

export interface PlanSourceProps {
  projectId: number;
  /** null — чат удалён. */
  chatId: number | null;
  messageId: number | null;
  children: ReactNode;
}

/** Откуда пункт или правка плана: ссылка на сообщение в чате или в его нити.
 *  Проект — в адресе: план смотрят и вне чатов, где выбран может быть другой. */
export const PlanSource = ({ projectId, chatId, messageId, children }: PlanSourceProps) => {
  const { t } = useTranslation();
  if (chatId === null) return <span>{t('plans.chatDeleted')}</span>;
  return (
    <Link
      className="link"
      to={{ pathname: `/chat/${chatId}`, search: `?project=${projectId}`, hash: `#msg-${messageId}` }}
    >
      {children}
    </Link>
  );
};
