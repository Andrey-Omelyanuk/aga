import { observer } from 'mobx-react-lite';
import { useState, type ReactNode } from 'react';
import { UserPlus, Users } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { UserName } from '@/components/core/UserName';
import { Button } from '@/components/ui/button';
import { ConfirmButton } from '@/components/ui/ConfirmButton';
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { chatApi, type Chat, type ChatParticipant } from '@/models/chat';
import me from '@/services/me';
import { useAction } from '@/utils/useAction';
import { Avatar } from './Avatar';

export interface ShareDialogProps {
  chat: Chat;
  onChanged: () => void;
}

/** Кнопка «Поделиться» и её окно: кто уже в чате и кого ещё можно позвать. Кто в
 *  чат не пишет, никого не зовёт — ему кнопка показывает участников, а
 *  позванному даёт выйти. */
export const ShareDialog = observer(({ chat, onChanged }: ShareDialogProps) => {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const { act, busy } = useAction(onChanged);
  const canInvite = chat.read_only === null;
  const label = canInvite ? t('chat.share') : t('chat.participants');
  const myId = me.user?.id;
  // Автор замороженного чата им не распоряжается.
  const own = chat.created_by_id === myId && !chat.frozen;

  const person = (p: ChatParticipant, action: ReactNode) => (
    <li key={p.id} data-testid="chat-person" className="flex min-h-9 items-center gap-2 text-sm">
      <Avatar {...p} size="sm" />
      <UserName className="min-w-0 flex-1 truncate" name={p.name} kind={p.kind} />
      {action}
    </li>
  );

  const memberAction = (p: ChatParticipant) => {
    if (p.id === chat.created_by_id) {
      return <span className="text-xs text-muted-foreground">{t('chat.author')}</span>;
    }
    if (p.id === myId) {
      return (
        <ConfirmButton
          variant="outline"
          size="sm"
          disabled={busy}
          dialogTitle={t('chat.leaveConfirmTitle')}
          dialogMessage={t('chat.leaveConfirmMessage')}
          confirmLabel={t('chat.leave')}
          onConfirm={() => act(() => chatApi.removeMember(chat.id, p.id), null, 'chat.leaveFailed')}
        >
          {t('chat.leave')}
        </ConfirmButton>
      );
    }
    return (
      own && (
        <Button
          variant="outline"
          size="sm"
          disabled={busy}
          onClick={() => void act(() => chatApi.removeMember(chat.id, p.id), null, 'chat.removeMemberFailed')}
        >
          {t('chat.removeMember')}
        </Button>
      )
    );
  };

  return (
    <>
      <Button
        variant="outline"
        size="sm"
        className="px-2 sm:px-3"
        aria-label={label}
        title={label}
        onClick={() => setOpen(true)}
      >
        {canInvite ? <UserPlus /> : <Users />}
        <span className="hidden sm:inline">{label}</span>
      </Button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent className="max-h-[85vh] w-[calc(100%-2rem)] max-w-sm overflow-y-auto rounded-lg">
          <DialogHeader>
            <DialogTitle className="text-base">{label}</DialogTitle>
            <DialogDescription>
              {canInvite ? t(chat.is_private ? 'chat.shareHintPrivate' : 'chat.shareHint') : t('chat.participantsHint')}
            </DialogDescription>
          </DialogHeader>
          {canInvite && chat.invitable.length > 0 && (
            <section>
              <h3 className="mb-1 text-xs text-muted-foreground">{t('chat.canInvite')}</h3>
              <ul data-testid="invitable">
                {chat.invitable.map((p) =>
                  person(
                    p,
                    <Button
                      size="sm"
                      disabled={busy}
                      onClick={() => void act(() => chatApi.invite(chat.id, p.id), null, 'chat.inviteFailed')}
                    >
                      {t('chat.invite')}
                    </Button>,
                  ),
                )}
              </ul>
            </section>
          )}
          <section>
            <h3 className="mb-1 text-xs text-muted-foreground">{t('chat.inChat')}</h3>
            <ul data-testid="members">{chat.participants.map((p) => person(p, memberAction(p)))}</ul>
          </section>
        </DialogContent>
      </Dialog>
    </>
  );
});
