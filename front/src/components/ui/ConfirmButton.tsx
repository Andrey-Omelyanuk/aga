import { useState, type ComponentProps, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';

export interface ConfirmButtonProps extends Omit<ComponentProps<typeof Button>, 'onClick'> {
  /** Что удаляется — подставляется в текст подтверждения. */
  name: string;
  /** Свои заголовок и текст попапа вместо общих. */
  dialogTitle?: string;
  dialogMessage?: string;
  /** Действие после подтверждения. */
  onConfirm: () => unknown;
  children: ReactNode;
}

/** Кнопка разрушающего действия: сначала попап подтверждения (`ConfirmDialog`),
 *  действие — только по «Удалить». Клик не всплывает к карточке-родителю. */
export function ConfirmButton(props: ConfirmButtonProps) {
  const { name, dialogTitle, dialogMessage, onConfirm, children, ...button } = props;
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  return (
    <span onClick={(e) => e.stopPropagation()}>
      <Button {...button} onClick={() => setOpen(true)}>
        {children}
      </Button>
      {open && (
        <ConfirmDialog
          title={dialogTitle ?? t('common.confirmDeleteTitle')}
          message={dialogMessage ?? t('common.confirmDeleteMessage', { name })}
          onConfirm={() => {
            setOpen(false);
            void onConfirm();
          }}
          onCancel={() => setOpen(false)}
        />
      )}
    </span>
  );
}
