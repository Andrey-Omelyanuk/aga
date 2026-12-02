import { useEffect } from 'react';
import { observer } from 'mobx-react-lite';
import { useSearchParams } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { Select } from '@/components/ui/select';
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
    <Page queries={[workstations]}>
      <div className="flex h-full overflow-hidden">
        <div className="flex w-80 flex-col border-r border-border bg-background">
          <div className="p-4 pb-1">
            <Select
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
          <div className="flex-1 overflow-auto px-4 py-3 text-sm">
            <FileTree />
          </div>
        </div>
        <FileViewer />
      </div>
    </Page>
  );
});

export default FilesPage;