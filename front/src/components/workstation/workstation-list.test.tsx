import { describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { MemoryRouter } from 'react-router-dom';
import { Workstation } from '@/models/workstation';
import { WorkstationList } from './WorkstationList';
import { renderLoaded } from '@/test/render';

describe('WorkstationList', () => {
  it('список станций как сайдбар: имя, handle, состояние; выбор отдаётся наверх', async () => {
    const ws = new Workstation({ id: 3, name: 'ws-3', state: 'ready', description: 'Rust 1.98' });
    const free = new Workstation({ id: 4, name: 'spare', state: 'down', description: '' });
    const onSelect = vi.fn();
    const { container } = await renderLoaded(
      <MemoryRouter>
        <WorkstationList
          title="Spaces"
          workstations={[ws, free]}
          selectedId={3}
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );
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
  });
});
