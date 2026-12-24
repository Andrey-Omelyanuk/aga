import { describe, expect, it, vi, beforeEach } from 'vitest';
import { act } from 'react';

vi.mock('@/services/http', () => ({
  default: { get: vi.fn(), put: vi.fn() },
  API_BASE: 'http://api.test',
}));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

import http from '@/services/http';
import { CoreFiles } from './CoreFiles';
import { renderLoaded } from '@/test/render';

const root = {
  path: '',
  address: '/f/p1~a',
  entries: [
    { name: 'docs', path: 'docs', is_dir: true, size: 0, content_type: '', address: '/f/p1~a/docs~b' },
    { name: 'a.txt', path: 'a.txt', is_dir: false, size: 5, content_type: 'text/plain', address: '/f/p1~a/a.txt~c' },
  ],
};

const docs = {
  path: 'docs',
  address: '/f/p1~a/docs~b',
  entries: [{ name: 'plan.md', path: 'docs/plan.md', is_dir: false, size: 4, content_type: 'text/markdown', address: '/f/p1~a/docs~b/plan.md~d' }],
};

async function render(canWrite: boolean, area: 'project' | 'user' = 'project') {
  return renderLoaded(<CoreFiles area={area} owner={1} canWrite={canWrite} />);
}

describe('CoreFiles', () => {
  beforeEach(() => {
    vi.mocked(http.get).mockReset();
    vi.mocked(http.put).mockReset();
    vi.mocked(http.get).mockImplementation(async (_url: string, cfg?: any) => ({
      data: cfg?.params?.path === 'docs' ? docs : root,
    }));
  });

  it('любой участник видит файлы проекта: у файла — ссылка на адрес с секретной частью', async () => {
    const { container } = await render(false);
    expect(http.get).toHaveBeenCalledWith('/files/project/1', { params: { path: '' } });
    const link = [...container.querySelectorAll('a')].find((a) => a.textContent === 'a.txt')!;
    expect(link.getAttribute('href')).toBe('http://api.test/f/p1~a/a.txt~c');
    // Адрес папки тоже можно отдать: по нему видно её содержимое.
    const folder = [...container.querySelectorAll('a')].find((a) => a.textContent === 'files.folderAddress')!;
    expect(folder.getAttribute('href')).toBe('http://api.test/f/p1~a');
  });

  it('папка открывается по клику, «выше» возвращает назад', async () => {
    const { container } = await render(false);
    const dir = [...container.querySelectorAll('button')].find((b) => b.textContent?.includes('docs/'))!;
    await act(async () => dir.click());
    expect(container.textContent).toContain('plan.md');
    const up = [...container.querySelectorAll('button')].find((b) => b.textContent?.includes('files.up'))!;
    await act(async () => up.click());
    expect(container.textContent).toContain('a.txt');
  });

  it('член команды загружает файл в текущую папку проекта', async () => {
    vi.mocked(http.put).mockResolvedValue({ data: {} });
    const { container } = await render(true);
    const input = container.querySelector('input[type="file"]') as HTMLInputElement;
    const file = new File(['hello'], 'a.txt');
    Object.defineProperty(input, 'files', { value: [file] });
    const upload = [...container.querySelectorAll('button')].find((b) => b.textContent === 'files.upload')!;
    await act(async () => upload.click());
    expect(http.put).toHaveBeenCalledWith('/files/project/1', file, {
      params: { path: 'a.txt' },
      headers: { 'Content-Type': 'application/octet-stream' },
    });
  });

  it('без права записи загрузки нет — и удаления нет ни у кого', async () => {
    const { container } = await render(false);
    expect(container.querySelector('input[type="file"]')).toBeNull();
    const { container: c2 } = await render(true);
    expect([...c2.querySelectorAll('button')].some((b) => /удал|delete/i.test(b.textContent ?? ''))).toBe(false);
  });

  it('личные файлы — своя область пользователя', async () => {
    await render(true, 'user');
    expect(http.get).toHaveBeenCalledWith('/files/user/1', { params: { path: '' } });
  });
});
