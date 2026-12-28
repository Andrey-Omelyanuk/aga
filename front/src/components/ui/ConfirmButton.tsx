import { useState, type ComponentProps } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';

export interface ConfirmButtonProps extends Omit<ComponentProps<typeof Button>, 'onClick'> {
  /** Что удаляется — для общего текста подтверждения; не нужно со своим `dialogMessage`. */
  name?: string;
  /** Свои заголовок, текст и кнопка попапа вместо общих «Удалить». */
  dialogTitle?: string;
  dialogMessage?: string;
  confirmLabel?: string;
  /** Кнопка отказа вместо «Отменить» — когда действие само называется отменой. */
  dismissLabel?: string;
  /** Действие после подтверждения. */
  onConfirm: () => unknown;
}

/** Кнопка разрушающего действия: сначала попап подтверждения (Esc, клик по фону
 *  и «Отменить» его закрывают), действие — только по кнопке в нём. Клик не
 *  всплывает к карточке-родителю. */
export function ConfirmButton(props: ConfirmButtonProps) {
  const { name, dialogTitle, dialogMessage, confirmLabel, dismissLabel, onConfirm, ...button } = props;
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const confirm = () => {
    setOpen(false);
    void onConfirm();
  };
  return (
    <span onClick={(e) => e.stopPropagation()}>
      <Button {...button} onClick={() => setOpen(true)} />
      {open && (
        <Dialog open onOpenChange={setOpen}>
          <DialogContent className="w-[calc(100%-2rem)] max-w-sm rounded-lg">
            <DialogHeader>
              <DialogTitle className="text-base">{dialogTitle ?? t('common.confirmDeleteTitle')}</DialogTitle>
              <DialogDescription>
                {dialogMessage ?? t('common.confirmDeleteMessage', { name })}
              </DialogDescription>
            </DialogHeader>
            <DialogFooter className="gap-2 sm:space-x-0">
              <Button variant="outline" size="sm" onClick={() => setOpen(false)}>
                {dismissLabel ?? t('common.cancel')}
              </Button>
              <Button variant="destructive" size="sm" onClick={confirm}>
                {confirmLabel ?? t('common.delete')}
              </Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      )}
    </span>
  );
}
