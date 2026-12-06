import { observer } from 'mobx-react-lite';
import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { addressUrl, coreFilesApi, type CoreFile, type CoreFolder, type FileAreaKind } from '@/models/files';
import { toaster } from '@/utils/toaster';

export interface CoreFilesProps {
  area: FileAreaKind;
  owner: number;
  /** Загружать файлы может член команды проекта / сам пользователь. */
  canWrite: boolean;
}

const formatSize = (n: number) => (n < 1024 ? `${n} B` : `${(n / 1024).toFixed(1)} KB`);

/** Файлы ядра одной области: папки (по клику — внутрь), файлы — ссылками
 *  на адрес с секретной частью (его можно отдать: открывается без входа),
 *  загрузка в текущую папку для тех, кто может писать. Удаления нет. */
export const CoreFiles = observer(({ area, owner, canWrite }: CoreFilesProps) => {
  const { t } = useTranslation();
  const [path, setPath] = useState('');
  const [folder, setFolder] = useState<CoreFolder | null>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const [name, setName] = useState('');

  const load = useCallback(async () => {
    try {
      setFolder(await coreFilesApi.list(area, owner, path));
    } catch {
      setFolder({ path, address: null, entries: [] });
    }
  }, [area, owner, path]);

  useEffect(() => {
    void load();
  }, [load]);

  const upload = async () => {
    const file = fileInput.current?.files?.[0];
    if (!file) return;
    const target = [path, name.trim() || file.name].filter(Boolean).join('/');
    try {
      await coreFilesApi.put(area, owner, target, file);
      toaster.show({ message: t('files.uploaded'), intent: 'success' });
      setName('');
      if (fileInput.current) fileInput.current.value = '';
      await load();
    } catch {
      toaster.show({ message: t('files.uploadError'), intent: 'danger' });
    }
  };

  const up = path.split('/').slice(0, -1).join('/');

  return (
    <div className="space-y-1.5 text-sm" data-testid={`core-files-${area}-${owner}`}>
      <div className="flex flex-wrap items-center gap-2 text-muted-foreground">
        <span>/{path}</span>
        {path && (
          <button className="link" onClick={() => setPath(up)}>
            ↑ {t('files.up')}
          </button>
        )}
        {folder?.address && (
          <a className="link" href={addressUrl(folder.address)} target="_blank" rel="noreferrer">
            {t('files.folderAddress')}
          </a>
        )}
      </div>
      {folder && folder.entries.length === 0 ? (
        <div className="text-muted-foreground">{t('files.empty')}</div>
      ) : (
        <ul>
          {folder?.entries.map((f: CoreFile) => (
            <li key={f.address} className="flex items-center gap-2">
              {f.is_dir ? (
                <button className="link" onClick={() => setPath(f.path)}>
                  📁 {f.name}/
                </button>
              ) : (
                <>
                  <a className="link" href={addressUrl(f.address)} target="_blank" rel="noreferrer">
                    {f.name}
                  </a>
                  <span className="text-xs text-muted-foreground">{formatSize(f.size)}</span>
                </>
              )}
            </li>
          ))}
        </ul>
      )}
      {canWrite && (
        <div className="flex flex-wrap items-center gap-2">
          <input ref={fileInput} type="file" aria-label={t('files.choose')} className="max-w-56 text-xs" />
          <Input
            className="max-w-48"
            aria-label={t('files.name')}
            placeholder={t('files.name')}
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
          <Button variant="secondary" onClick={upload}>
            {t('files.upload')}
          </Button>
        </div>
      )}
    </div>
  );
});
