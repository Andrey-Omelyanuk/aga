import { describe, expect, it, vi } from 'vitest';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { readFileSync } from 'node:fs';

vi.mock('@/services/http', () => ({
  default: { get: vi.fn() },
}));

import http from '@/services/http';
import ChangesPage from '@/pages/app/changes';
import { renderLoaded } from '@/test/render';

async function renderChanges(id: string) {
  return renderLoaded(
    <MemoryRouter initialEntries={[`/workstations/${id}/changes`]}>
      <Routes>
        <Route path="workstations/:id/changes" element={<ChangesPage />} />
      </Routes>
    </MemoryRouter>,
  );
}

describe('ChangesPage', () => {
  it('при отсутствии изменений страница так и говорит и ведёт назад к станции', async () => {
    const get = http.get as unknown as ReturnType<typeof vi.fn>;
    get.mockResolvedValue({ data: { base: 'origin/main', changed: false, diff: '' } });

    const { container } = await renderChanges('1');
    expect(container.textContent).toContain('workstations.noChanges');
    // Назад — к той же станции: страницу открывают из неё.
    expect(container.querySelector('a')!.getAttribute('href')).toBe('/spaces/1');
  });

  it('показывает изменения файлов против дефолтной ветки: дифф и базу', async () => {
    const get = http.get as unknown as ReturnType<typeof vi.fn>;
    get.mockResolvedValue({
      data: {
        base: 'origin/main',
        changed: true,
        diff: [
          'diff --git a/README.md b/README.md',
          '--- a/README.md',
          '+++ b/README.md',
          '@@ -1 +1 @@',
          '-старое',
          '+новое',
          'diff --git a/new.txt b/new.txt',
          'new file mode 100644',
          '--- /dev/null',
          '+++ b/new.txt',
          '+свежий файл',
        ].join('\n'),
      },
    });

    const { container } = await renderChanges('1');
    const text = container.textContent ?? '';
    expect(text).toContain('workstations.comparedWith');
    expect(text).toContain('README.md');
    expect(text).toContain('-старое');
    expect(text).toContain('+новое');
    expect(text).toContain('+свежий файл');
  });

  it('только показывает изменения: коммитить и пушить страница не даёт', async () => {
    const get = http.get as unknown as ReturnType<typeof vi.fn>;
    get.mockResolvedValue({
      data: { base: null, changed: true, diff: 'diff --git a/x b/x\n+X\n' },
    });

    const { container } = await renderChanges('1');
    const text = container.textContent ?? '';
    expect(text).not.toMatch(/коммит|пушить|запушить|commit|push/i);

    // На странице нет ни кнопок, ни действий записи в git.
    const source = readFileSync('src/pages/app/changes.tsx', 'utf-8');
    expect(source).not.toMatch(/commit|push|закоммит/i);
    expect(source).not.toMatch(/\.post\(|action\(/);
  });
});