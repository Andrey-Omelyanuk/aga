import { describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { createRoot } from 'react-dom/client';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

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

describe('FilesPage', () => {
  it('ссылка «Файлы» из списка станций открывает файлы этой станции', async () => {
    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(
        <MemoryRouter initialEntries={['/files?space=3']}>
          <Routes>
            <Route path="files" element={<FilesPage />} />
          </Routes>
        </MemoryRouter>,
      );
    });
    expect(selectWorkstation).toHaveBeenCalledWith(3);
    act(() => root.unmount());
  });
});
