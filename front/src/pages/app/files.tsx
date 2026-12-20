import { useEffect } from 'react';
import { observer } from 'mobx-react-lite';
import { useSearchParams } from 'react-router-dom';
import { cn } from '@/lib/utils';
import { Page } from '@/components/core/Page';
import { FileTree } from '@/components/files/FileTree';
import { FileViewer } from '@/components/files/FileViewer';
import { fileBrowser } from '@/models/files';
import { Workstation } from '@/models/workstation';
import { useQuery } from '@/utils/mobx';

const FilesPage = observer(() => {
  const [workstations] = useQuery(Workstation, { autoupdate: true });
  // Ссылка «Файлы» из деталей space: `?space=<id>` открывает её станцию.
  const [params] = useSearchParams();
  const fromList = params.get('space') ?? params.get('ws');
  useEffect(() => {
    if (fromList) fileBrowser.selectWorkstation(Number(fromList));
  }, [fromList]);
  const selected = workstations.items.find((w) => w.id === fileBrowser.workstationId);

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
          {fileBrowser.workstationId !== null && (
            <div className="flex shrink-0 items-center border-b border-border p-2 px-3 sm:px-4">
              <div className="flex h-9 min-w-0 items-center truncate text-sm font-medium text-foreground">
                {selected?.displayName ?? `space-${fileBrowser.workstationId}`}
              </div>
            </div>
          )}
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
