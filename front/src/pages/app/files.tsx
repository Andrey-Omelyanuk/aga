import { useEffect } from 'react';
import { observer } from 'mobx-react-lite';
import { useSearchParams } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { Select } from '@/components/ui/select';
import { cn } from '@/lib/utils';
import { Page } from '@/components/core/Page';
import { FileTree } from '@/components/files/FileTree';
import { FileViewer } from '@/components/files/FileViewer';
import { Workstation } from '@/models/workstation';
import { fileBrowser } from '@/models/files';
import { useQuery } from '@/utils/mobx';

const FilesPage = observer(() => {
  const { t } = useTranslation();
  const [workstations] = useQuery(Workstation, { autoupdate: true });
  // Ссылка «Файлы» из списка станций: `?ws=<id>` открывает её станцию.
  const [params] = useSearchParams();
  const fromList = params.get('ws');
  useEffect(() => {
    if (fromList) fileBrowser.selectWorkstation(Number(fromList));
  }, [fromList]);

  return (
    <Page queries={[workstations]} className="h-full">
      {/* Телефон: либо дерево, либо открытый файл (назад — в FileViewer);
          с md — две колонки. */}
      <div className="flex h-full overflow-hidden">
        <div
          className={cn(
            'w-full flex-col border-border bg-background md:flex md:w-72 md:border-r lg:w-80',
            fileBrowser.currentPath ? 'hidden' : 'flex',
          )}
        >
          <div className="p-3 pb-1 sm:p-4 sm:pb-1">
            <Select
              className="w-full"
              value={fileBrowser.workstationId ? String(fileBrowser.workstationId) : ''}
              onChange={(e) =>
                fileBrowser.selectWorkstation(e.target.value ? Number(e.target.value) : null)
              }
            >
              <option value="">{t('files.selectWorkstation')}</option>
              {workstations.items
                .filter((ws) => ws.isReady)
                .map((ws) => (
                  <option key={ws.id} value={String(ws.id)}>
                    {ws.handle} «{ws.name}» ({ws.state})
                  </option>
                ))}
            </Select>
          </div>
          <div className="flex-1 overflow-auto px-3 py-3 text-sm sm:px-4">
            <FileTree />
          </div>
        </div>
        <FileViewer />
      </div>
    </Page>
  );
});

export default FilesPage;