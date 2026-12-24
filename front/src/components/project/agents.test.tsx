import { describe, expect, it } from 'vitest';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { AgentEditor } from './AgentEditor';
import { Agent, type CatalogItem } from '@/models/project';
import { User } from '@/models/core';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const owner = new User();
owner.id = 2;
owner.name = 'alice';
owner.kind = 'human';

const agent = new Agent();
agent.id = 1;
agent.user_id = 2;
agent.user_name = 'alice';
agent.description = 'Правила alice';
agent.max_iterations = 5;
agent.llm_id = null;
agent.skills = ['review'];
agent.mcp = [];
agent.enabled = false;
agent.is_admin = false;

const skills: CatalogItem[] = [{ id: 1, name: 'review', content: 'чеклист', deleted: false }];

function render(node: React.ReactNode) {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root: Root = createRoot(container);
  act(() => root.render(node));
  return { container, root };
}

describe('AgentEditor', () => {
  it('читателю показывает настройки только для просмотра', () => {
    const viewer = render(
      <AgentEditor
        agent={agent}
        users={[owner]}
        skills={skills}
        connections={[]}
        mcpServers={[]}
        canEdit={false}
        onSaved={() => {}}
      />,
    );
    expect(viewer.container.querySelector('fieldset')?.disabled).toBe(true);
    expect(viewer.container.textContent).not.toContain('agents.save');
    // Настройки видны и при просмотре.
    expect(
      (viewer.container.querySelector('textarea') as HTMLTextAreaElement).value,
    ).toBe('Правила alice');
    expect(
      (viewer.container.querySelector('input[aria-label="skill review"]') as HTMLInputElement).checked,
    ).toBe(true);
    act(() => viewer.root.unmount());
  });

  it('списка инструментов у агента нет', () => {
    const editor = render(
      <AgentEditor
        agent={agent}
        users={[owner]}
        skills={skills}
        connections={[]}
        mcpServers={[]}
        canEdit
        onSaved={() => {}}
      />,
    );
    // Все поля настроек: LLM, лимит шагов, правила и скиллы каталога.
    const fields = [...editor.container.querySelectorAll('select, input, textarea')];
    expect(fields.map((f) => f.getAttribute('aria-label') ?? f.closest('label')?.textContent)).toEqual([
      'agents.llmConnectionagents.defaultLlm',
      'agents.maxIterations',
      'agents.rulesPlaceholder',
      'skill review',
    ]);
    act(() => editor.root.unmount());
  });

  it('владельцу/админу бота даёт править настройки; пользователя агента не перевыбрать', () => {
    const editor = render(
      <AgentEditor
        agent={agent}
        users={[owner]}
        skills={skills}
        connections={[]}
        mcpServers={[]}
        canEdit
        onSaved={() => {}}
      />,
    );
    expect(editor.container.querySelector('fieldset')?.disabled).toBe(false);
    expect(editor.container.textContent).toContain('agents.save');
    // Пользователя агента не перевыбрать: выбор — только подключение к LLM.
    expect(editor.container.querySelectorAll('select').length).toBe(1);
    act(() => editor.root.unmount());
  });

  it('агента не удалить ни админу, ни пользователю', () => {
    for (const canEdit of [true, false]) {
      const { container, root } = render(
        <AgentEditor
          agent={agent}
          users={[owner]}
          skills={skills}
          connections={[]}
          mcpServers={[]}
          canEdit={canEdit}
          onSaved={() => {}}
        />,
      );
      expect(container.textContent).not.toContain('agents.delete');
      act(() => root.unmount());
    }
  });
});
