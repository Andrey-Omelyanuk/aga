import { describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { MemoryRouter } from 'react-router-dom';
import { createRoot, type Root } from 'react-dom/client';
import { Workstation } from '@/models/workstation';
import { WorkstationList } from './WorkstationList';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('WorkstationList', () => {
  it('список станций как сайдбар: имя, handle, состояние; выбор отдаётся наверх', async () => {
    const ws = new Workstation({ id: 3, name: 'ws-3', state: 'ready', description: 'Rust 1.98' });
    const free = new Workstation({ id: 4, name: 'spare', state: 'down', description: '' });
    const onSelect = vi.fn();
    const container = document.createElement('div');
    document.body.appendChild(container);
    const root: Root = createRoot(container);
    await act(async () => {
      root.render(
        <MemoryRouter>
          <WorkstationList
            title="Spaces"
            workstations={[ws, free]}
            selectedId={3}
            onSelect={onSelect}
          />
        </MemoryRouter>,
      );
    });
    const held = container.querySelector('[data-testid="station-3"]')!.textContent ?? '';
    expect(held).toContain('space-3');
    expect(held).not.toContain('ws-3');
    expect(held).toContain('ready');
    await act(async () => {
      (container.querySelector('[data-testid="station-4"]') as HTMLButtonElement).click();
    });
    expect(onSelect).toHaveBeenCalledWith(4);
    // Держателя, гостей и кнопок освобождения в списке нет.
    expect(container.textContent).not.toContain('workstations.holder');
    expect(container.textContent).not.toContain('workstations.guest');
    expect(container.textContent).not.toContain('workstations.free_action');
    act(() => root.unmount());
  });
});
