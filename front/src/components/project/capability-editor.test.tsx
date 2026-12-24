import { describe, expect, it } from 'vitest';
import { act } from 'react';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { CapabilityEditor } from './CapabilityEditor';
import type { CatalogItem } from '@/models/project';
import { render } from '@/test/render';

function renderEditor(
  items: CatalogItem[],
  deleted: CatalogItem[],
  kind: 'skills' | 'shortcuts' = 'skills',
) {
  return render(
    <MemoryRouter initialEntries={[`/config/${kind}`]}>
      <Routes>
        <Route
          path="config/:kind/:id?"
          element={<CapabilityEditor kind={kind} items={items} deleted={deleted} onChanged={() => {}} />}
        />
      </Routes>
    </MemoryRouter>,
  );
}

function clickItem(container: HTMLElement, name: string) {
  const row = [...container.querySelectorAll('button')].find(
    (b) => b.textContent?.trim() === name,
  );
  expect(row, `row for ${name}`).toBeDefined();
  act(() => row!.dispatchEvent(new MouseEvent('click', { bubbles: true })));
}

describe('CapabilityEditor', () => {
  it('lists skills on the left and edits the selected one on the right', () => {
    const items: CatalogItem[] = [
      { id: 5, name: 'git', content: 'Ветки и коммиты', deleted: false },
      { id: 1, name: 'review', content: 'Проверять диф и тесты', deleted: false },
    ];
    const { container } = renderEditor(items, []);
    const text = container.textContent ?? '';

    // Список слева содержит имя записи.
    expect(text).toContain('review');
    // Пока ничего не выбрано, открыта первая запись.
    expect(container.querySelector('input[value="git"]')).not.toBeNull();
    clickItem(container, 'review');
    expect(container.querySelector('input[value="review"]')).not.toBeNull();
    expect(container.textContent).toContain('Проверять диф и тесты');
    // История открывается на конкретную запись.
    expect(container.querySelector('a[href="/skills/1/history"]')).not.toBeNull();
  });

  it('shows deleted records in the «Удалённые» list with their history', () => {
    const deleted: CatalogItem[] = [
      { id: 3, name: 'old-skill', content: '', deleted: true },
    ];
    const { container } = renderEditor([], deleted);
    const text = container.textContent ?? '';

    expect(text).toContain('config.deleted');
    expect(text).toContain('old-skill');
    expect(container.querySelector('a[href="/skills/3/history"]')).not.toBeNull();
  });

  it('edits shortcuts: name and text on the right, history on the record', () => {
    const items: CatalogItem[] = [
      { id: 7, name: 'review', content: 'Проверять диф', deleted: false },
    ];
    const { container } = renderEditor(items, [], 'shortcuts');
    const text = container.textContent ?? '';

    // Сокращения — отдельный вид: заголовок создания и ссылка на историю
    // ведут на /shortcuts, а не на скиллы.
    expect(text).toContain('config.newShortcut');
    expect(text).toContain('review');
    expect(container.querySelector('a[href="/shortcuts/7/history"]')).not.toBeNull();
    clickItem(container, 'review');
    expect(container.textContent).toContain('Проверять диф');
  });
});