import { expect, it } from 'vitest';
import { AgentEditor } from './AgentEditor';
import { Agent } from '@/models/project';
import { User } from '@/models/core';
import { field, render } from '@/test/render';

const owner = new User({ id: 2, name: 'alice', kind: 'human' });
const agent = new Agent({
  id: 1,
  user_id: 2,
  user_name: 'alice',
  description: 'Правила alice',
  max_iterations: 5,
  llm_id: null,
  skills: ['review'],
  mcp: [],
  enabled: false,
  is_admin: false,
});

const show = (canEdit: boolean) =>
  render(
    <AgentEditor
      agent={agent}
      users={[owner]}
      skills={[{ id: 1, name: 'review', content: 'чеклист', deleted: false }]}
      connections={[]}
      mcpServers={[]}
      canEdit={canEdit}
      onSaved={() => {}}
    />,
  ).container;

const buttons = (container: HTMLElement) => [...container.querySelectorAll('button')].map((b) => b.textContent);

it('читателю настройки видны, но не меняются: кнопок нет', () => {
  const viewer = show(false);
  expect(viewer.querySelector('fieldset')?.disabled).toBe(true);
  expect(buttons(viewer)).toEqual([]);
  expect(field(viewer, 'agents.rulesPlaceholder').value).toBe('Правила alice');
  expect(field(viewer, 'skill review').checked).toBe(true);
});

it('владелец (у бота — админ) правит настройки; удалить агента нельзя — только сохранить', () => {
  const editor = show(true);
  expect(editor.querySelector('fieldset')?.disabled).toBe(false);
  expect(buttons(editor)).toEqual(['agents.save']);
});

it('в настройках только LLM, лимит шагов, правила и скиллы: ни пользователя, ни списка инструментов', () => {
  const fields = [...show(true).querySelectorAll('select, input, textarea')];
  expect(fields.map((f) => f.getAttribute('aria-label') ?? f.closest('label')?.textContent)).toEqual([
    'agents.llmConnectionagents.defaultLlm',
    'agents.maxIterations',
    'agents.rulesPlaceholder',
    'skill review',
  ]);
});
