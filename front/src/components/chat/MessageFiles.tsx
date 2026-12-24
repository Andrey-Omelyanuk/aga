import { useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Dialog, DialogContent, DialogTitle } from '@/components/ui/dialog';
import { addressUrl, type CoreFile } from '@/models/files';
import { formatPlayTime } from '@/utils/dates';

export interface MessageFilesProps {
  files: CoreFile[];
  /** Замечание к месту ролика (`0:07`); нет — в чат писать нельзя. */
  onRemark?: (time: string) => void;
}

/** Файлы сообщения: фото, видео и звук — прямо в чате, остальное — ссылкой. */
export function MessageFiles({ files, onRemark }: MessageFilesProps) {
  return (
    <div className="mt-1.5 flex flex-wrap items-start gap-1.5">
      {files.map((file) => (
        <MessageFile key={file.address} file={file} onRemark={onRemark} />
      ))}
    </div>
  );
}

function MessageFile({ file, onRemark }: { file: CoreFile; onRemark?: (time: string) => void }) {
  // Тип — по расширению: формат, которого браузер не знает, выяснится при загрузке.
  const [broken, setBroken] = useState(false);
  const onError = () => setBroken(true);
  const src = addressUrl(file.address);
  const kind = broken ? '' : file.content_type.split('/')[0];
  if (kind === 'image') return <Photo name={file.name} src={src} onError={onError} />;
  if (kind === 'video') return <Video name={file.name} src={src} onError={onError} onRemark={onRemark} />;
  if (kind === 'audio')
    return (
      <audio
        controls
        preload="metadata"
        aria-label={file.name}
        title={file.name}
        className="w-full max-w-md"
        src={src}
        onError={onError}
      />
    );
  return (
    <a
      data-testid="message-file"
      className="inline-flex max-w-full items-center rounded-lg border border-border bg-background px-2.5 py-1 text-[13px] hover:bg-muted"
      href={src}
      target="_blank"
      rel="noreferrer"
    >
      <span className="truncate">{file.name}</span>
    </a>
  );
}

interface MediaProps {
  name: string;
  src: string;
  onError: () => void;
}

function Photo({ name, src, onError }: MediaProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  return (
    <>
      <button
        type="button"
        className="max-w-full overflow-hidden rounded-lg border border-border focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
        onClick={() => setOpen(true)}
      >
        <img src={src} alt={name} loading="lazy" className="max-h-64 max-w-full object-contain" onError={onError} />
      </button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent
          aria-describedby={undefined}
          className="flex w-auto max-w-[96vw] flex-col gap-2 p-2 sm:rounded-lg"
        >
          <img src={src} alt={name} className="max-h-[85dvh] max-w-full object-contain" />
          <div className="flex items-baseline gap-3 px-1">
            <DialogTitle className="min-w-0 flex-1 truncate text-sm font-normal">{name}</DialogTitle>
            <a className="link shrink-0 text-sm" href={src} target="_blank" rel="noreferrer">
              {t('files.openOriginal')}
            </a>
          </div>
        </DialogContent>
      </Dialog>
    </>
  );
}

function Video({ name, src, onError, onRemark }: MediaProps & { onRemark?: (time: string) => void }) {
  const { t } = useTranslation();
  const player = useRef<HTMLVideoElement>(null);
  const remark = () => {
    if (!player.current) return;
    // Замечание пишут к кадру, который видно.
    player.current.pause();
    onRemark?.(formatPlayTime(player.current.currentTime));
  };
  return (
    <div className="max-w-full">
      <video
        ref={player}
        controls
        playsInline
        preload="metadata"
        aria-label={name}
        title={name}
        className="max-h-96 max-w-full rounded-lg border border-border"
        src={src}
        onError={onError}
      />
      {onRemark && (
        <button type="button" className="link text-xs" onClick={remark}>
          {t('files.remark')}
        </button>
      )}
    </div>
  );
}
