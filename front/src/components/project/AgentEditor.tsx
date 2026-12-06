import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Card, CardTitle } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Select } from '@/components/ui/select';
import { UserName } from '@/components/core/UserName';
import { toaster } from '@/utils/toaster';
import {
  agentApi,
  type Agent,
  type AgentPayload,
  type CatalogItem,
  type Llm,
  type McpServer,
} from '@/models/project';
import type { User } from '@/models/core';

export interface AgentEditorProps {
  agent: Agent;
  /** Пользователи aga: по ним видно, бот ли пользователь агента. */
  users: User[];
  skills: CatalogItem[];
  connections: Llm[];
  mcpServers: McpServer[];
  /** Настройки меняет пользователь агента, а агента бота — глобальный админ;
   *  остальным — просмотр (см. `canConfigure`). */
  canEdit: boolean;
  onSaved: () => void;
}

const payloadOf = (a: Agent): AgentPayload => ({
  user_id: a.user_id,
  description: a.description,
  tools: [...a.tools],
  max_iterations: a.max_iterations,
  llm_id: a.llm_id ?? null,
  skills: [...a.skills],
  mcp: [...a.mcp],
  enabled: a.enabled,
});

/** Настройки агента: правила, инструменты, скиллы и MCP-серверы каталога по
 *  имени, подключение к LLM (любое из списка админа), лимит шагов.
 *  Сохраняется целиком; пользователь агента не меняется, удаления нет — агента
 *  выключают. */
export const AgentEditor = observer((props: AgentEditorProps) => {
  const { t } = useTranslation();
  const { agent, users, skills, connections, mcpServers, canEdit, onSaved } = props;
  const [draft, setDraft] = useState<AgentPayload>(() => payloadOf(agent));
  const [toolDraft, setToolDraft] = useState('');
  const [saving, setSaving] = useState(false);

  const patch = (p: Partial<AgentPayload>) => setDraft((d) => ({ ...d, ...p }));
  const toggleIn = (list: string[], name: string, on: boolean) =>
    on ? [...list.filter((n) => n !== name), name] : list.filter((n) => n !== name);

  const owner = users.find((u) => u.id === agent.user_id);

  const addTool = () => {
    const tool = toolDraft.trim();
    if (!tool) return;
    if (!draft.tools.includes(tool)) patch({ tools: [...draft.tools, tool] });
    setToolDraft('');
  };

  const save = async () => {
    setSaving(true);
    try {
      await agentApi.update(agent.id, draft);
      toaster.show({ message: t('agents.saved'), intent: 'success' });
      onSaved();
    } catch {
      toaster.show({ message: t('agents.saveFailed'), intent: 'danger' });
    } finally {
      setSaving(false);
    }
  };

  return (
    <Card>
      <CardTitle>
        <UserName name={agent.user_name} kind={owner?.kind} at />
      </CardTitle>
      <fieldset disabled={!canEdit} className="space-y-3">
        <label className="flex items-center gap-2 text-sm text-muted-foreground">
          <span className="w-32">{t('agents.llmConnection')}</span>
          <Select
            className="max-w-52"
            value={draft.llm_id != null ? String(draft.llm_id) : ''}
            onChange={(e) => patch({ llm_id: e.target.value ? Number(e.target.value) : null })}
          >
            <option value="">{t('agents.defaultLlm')}</option>
            {connections.map((c) => (
              <option key={c.id} value={String(c.id)}>
                {c.name}
              </option>
            ))}
          </Select>
        </label>
        <label className="flex items-center gap-2 text-sm text-muted-foreground">
          <span className="w-32">{t('agents.maxIterations')}</span>
          <Input
            type="number"
            min={1}
            className="max-w-24"
            value={draft.max_iterations}
            onChange={(e) => patch({ max_iterations: Math.max(1, Number(e.target.value) || 1) })}
          />
        </label>
        <textarea
          className="min-h-[60px] w-full rounded-lg border border-input bg-transparent px-3 py-2 text-base outline-none placeholder:text-muted-foreground focus-visible:ring-1 focus-visible:ring-ring md:text-sm"
          placeholder={t('agents.rulesPlaceholder')}
          aria-label={t('agents.rulesPlaceholder')}
          value={draft.description}
          onChange={(e) => patch({ description: e.target.value })}
        />
        <div>
          <div className="mb-1 flex items-center gap-2">
            <span className="text-xs font-medium text-muted-foreground">{t('agents.tools')}</span>
            {canEdit && (
              <>
                <Input
                  className="h-7 max-w-60 text-xs md:text-xs"
                  placeholder={t('agents.toolNamePlaceholder')}
                  value={toolDraft}
                  onChange={(e) => setToolDraft(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') addTool();
                  }}
                />
                <Button variant="outline" size="sm" onClick={addTool} disabled={!toolDraft.trim()}>
                  {t('agents.add')}
                </Button>
              </>
            )}
          </div>
          {draft.tools.length === 0 ? (
            <div className="text-xs text-muted-foreground">{t('agents.noTools')}</div>
          ) : (
            <div className="flex flex-wrap gap-1.5">
              {draft.tools.map((tool) => (
                <span
                  key={tool}
                  className="inline-flex items-center gap-1.5 rounded-md border border-input bg-muted/40 px-2 py-0.5 text-xs text-foreground"
                >
                  {tool}
                  {canEdit && (
                    <button
                      className="text-muted-foreground hover:text-destructive"
                      title={t('agents.deleteTool')}
                      onClick={() => patch({ tools: draft.tools.filter((x) => x !== tool) })}
                    >
                      ×
                    </button>
                  )}
                </span>
              ))}
            </div>
          )}
        </div>
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <div className="space-y-1">
            <div className="text-xs font-medium text-muted-foreground">{t('agents.skills')}</div>
            {skills.length === 0 && (
              <div className="text-xs text-muted-foreground">{t('agents.skillsEmpty')}</div>
            )}
            {skills.map((item) => (
              <label key={item.name} className="flex items-center gap-2 text-xs">
                <input
                  type="checkbox"
                  aria-label={`skill ${item.name}`}
                  checked={draft.skills.includes(item.name)}
                  onChange={(e) => patch({ skills: toggleIn(draft.skills, item.name, e.target.checked) })}
                />
                <span className="w-32 truncate">{item.name}</span>
              </label>
            ))}
          </div>
          <div className="space-y-1">
            <div className="text-xs font-medium text-muted-foreground">{t('agents.mcpServers')}</div>
            {mcpServers.length === 0 && (
              <div className="text-xs text-muted-foreground">{t('agents.mcpEmpty')}</div>
            )}
            {mcpServers.map((server) => (
              <label key={server.id} className="flex items-center gap-2 text-xs">
                <input
                  type="checkbox"
                  aria-label={`MCP ${server.name}`}
                  checked={draft.mcp.includes(server.name)}
                  onChange={(e) => patch({ mcp: toggleIn(draft.mcp, server.name, e.target.checked) })}
                />
                <span className="w-32 truncate">{server.name}</span>
                <span className="text-muted-foreground">{server.transport}</span>
              </label>
            ))}
          </div>
        </div>
      </fieldset>
      {canEdit && (
        <div className="mt-3 flex gap-2">
          <Button onClick={save} disabled={saving}>
            {t('agents.save')}
          </Button>
        </div>
      )}
    </Card>
  );
});
