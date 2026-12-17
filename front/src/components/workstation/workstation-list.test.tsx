import { describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { MemoryRouter } from 'react-router-dom';
import { createRoot, type Root } from 'react-dom/client';
import { Workstation } from '@/models/workstation';
import { WorkstationList } from './WorkstationList';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

describe('WorkstationList', () => {
  it('в списке станций видны имя, состояние, описание и ссылки', async () => {
    const ws = new Workstation({
      id: 3,
      name: 'build',
      state: 'ready',
      description: 'Rust 1.98 и Docker для интеграционных тестов',
    });
    const free = new Workstation({ id: 4, name: 'spare', state: 'ready', description: '' });
    const container = document.createElement('div');
    document.body.appendChild(container);
    const root: Root = createRoot(container);
    await act(async () => {
      root.render(
        <MemoryRouter>
          <WorkstationList title="Станции" workstations={[ws, free]} />
        </MemoryRouter>,
      );
    });
    const held = container.querySelector('[data-testid="station-3"]')!.textContent ?? '';
    expect(held).toContain('ws-3');
    expect(held).toContain('Rust 1.98 и Docker для интеграционных тестов');
    expect(container.querySelector('[data-testid="station-4"]')!.textContent ?? '').toContain(
      'workstations.noDescription',
    );
    expect(container.querySelector('a[href="/files?ws=3"]')?.textContent).toBe('workstations.files');
    expect(container.querySelector('a[href="/workstations/3/changes"]')?.textContent).toBe(
      'workstations.changes',
    );
    // Держателя, гостей и кнопки освобождения в списке нет.
    expect(container.textContent).not.toContain('workstations.holder');
    expect(container.textContent).not.toContain('workstations.guest');
    expect(container.textContent).not.toContain('workstations.free_action');
    act(() => root.unmount());
  });
});
