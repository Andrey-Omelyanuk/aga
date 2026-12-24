import { describe, expect, it, vi } from 'vitest';
import { MemoryRouter, Route, Routes } from 'react-router-dom';

const selectWorkstation = vi.fn();
vi.mock('@/models/files', () => ({
  fileBrowser: { workstationId: null, selectWorkstation: (id: number) => selectWorkstation(id) },
}));
vi.mock('@/utils/mobx', () => ({
  useQuery: () => [{ items: [] }, Promise.resolve(true)],
}));
vi.mock('@/components/core/Page', () => ({
  Page: ({ children }: { children: React.ReactNode }) => <div>{children}</div>,
}));
vi.mock('@/components/files/FileTree', () => ({ FileTree: () => null }));
vi.mock('@/components/files/FileViewer', () => ({ FileViewer: () => null }));

import FilesPage from './files';
import { renderLoaded } from '@/test/render';

describe('FilesPage', () => {
  it('ссылка «Файлы» из списка станций открывает файлы этой станции', async () => {
    await renderLoaded(
      <MemoryRouter initialEntries={['/files?space=3']}>
        <Routes>
          <Route path="files" element={<FilesPage />} />
        </Routes>
      </MemoryRouter>,
    );
    expect(selectWorkstation).toHaveBeenCalledWith(3);
  });
});
