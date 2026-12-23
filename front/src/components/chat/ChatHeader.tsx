import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { chatApi, type Chat } from '@/models/chat';
import me from '@/services/me';
import { toaster } from '@/utils/toaster';
import { Avatar } from './Avatar';

const MAX_AVATARS = 5;

export interface ChatHeaderProps {
  chat: Chat;
  projectName?: string;
  /** Телефон: назад к списку чатов. */
  onBack: () => void;
  onChanged: () => void;
}

/** Шапка чата: название, проект, участники; владельцу и админу — «Закрыть». */
export const ChatHeader = observer(({ chat, projectName, onBack, onChanged }: ChatHeaderProps) => {
  const { t } = useTranslation();
  const [confirming, setConfirming] = useState(false);
  const closed = chat.state !== 'OPEN';
  const canClose =
    !closed && !!me.user && (me.user.is_super_user || chat.created_by_id === me.user.id);
  const people = chat.participants ?? [];

  const close = async () => {
    setConfirming(false);
    try {
      await chatApi.close(chat.id);
      onChanged();
    } catch {
      toaster.show({ message: t('chat.closeFailed'), intent: 'danger' });
    }
  };

  return (
    <header className="flex min-h-14 items-center gap-3 border-b border-border px-4 py-2">
      <Button
        variant="ghost"
        size="sm"
        className="-ml-2 px-2 md:hidden"
        aria-label={t('common.back')}
        onClick={onBack}
      >
        ←
      </Button>
      <div className="min-w-0 flex-1">
        <h1 className="truncate text-sm font-semibold" title={chat.title || undefined}>
          {chat.title || t('chat.untitled')}
        </h1>
        <p className="truncate text-xs text-muted-foreground">
          {[projectName ?? t('chat.noProject'), closed && t('chat.closed')].filter(Boolean).join(', ')}
        </p>
      </div>
      {people.length > 0 && (
        <div
          className="hidden shrink-0 items-center sm:flex"
          role="img"
          aria-label={`${t('chat.participants')}: ${people.map((p) => p.name).join(', ')}`}
          title={people.map((p) => p.name).join(', ')}
        >
          {people.slice(0, MAX_AVATARS).map((p) => (
            <Avatar key={p.id} {...p} size="sm" className="-ml-1.5 ring-2 ring-background first:ml-0" />
          ))}
          {people.length > MAX_AVATARS && (
            <span className="ml-1 text-xs text-muted-foreground">+{people.length - MAX_AVATARS}</span>
          )}
        </div>
      )}
      {canClose && (
        <Button variant="outline" size="sm" className="shrink-0" onClick={() => setConfirming(true)}>
          {t('chat.closeChat')}
        </Button>
      )}
      {confirming && (
        <ConfirmDialog
          title={t('chat.closeConfirmTitle')}
          message={t('chat.closeConfirmMessage')}
          confirmLabel={t('chat.closeChat')}
          onConfirm={() => void close()}
          onCancel={() => setConfirming(false)}
        />
      )}
    </header>
  );
});
