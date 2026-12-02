import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Card, CardMeta } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { Input } from '@/components/ui/input';
import { Select } from '@/components/ui/select';
import { toaster } from '@/utils/toaster';
import {
  agentSetApi,
  type Agent,
  type AgentCapability,
  type CatalogItem,
  type Llm,
  type McpServer,
} from '@/models/project';
import type { User } from '@/models/core';
export interface AgentSetEditorProps {
  setId: number;
  name: string;
  agents: Agent[];
  skills: CatalogItem[];
  /** Подключения к LLM: у агента набора выбирается одно из них. */
  connections: Llm[];
  /** Пользователи чата: агент привязывается к одному — слушает его сообщения
   * и отвечает от его имени (режим `aga agent`). */
  users: User[];
  /** Каталог MCP-серверов: агенту отмечаются нужные (по имени). */
  mcpServers?: McpServer[];
  onSaved: () => void;
}

const emptyAgent = (name: string): Agent => ({
  name,
  description: '',
  tools: [],
  max_iterations: 3,
  llm_id: null,
  parent_id: null,
  parent: null,
  skills: [],
  territory: { folder: name, excludes: [] },
  listen_user_id: null,
  mcp: [],
});

/** Редактор состава набора: агенты, их территория (по дереву), данные скиллы
 * по имени (без версии), инструменты, MCP-серверы, выбранное подключение к LLM.
 * Сохраняется целиком (PATCH). */
export const AgentSetEditor = observer((props: AgentSetEditorProps) => {
  const { t } = useTranslation();
  const { setId, skills, connections, users, onSaved } = props;
  const mcpServers = props.mcpServers ?? [];
  const [name, setName] = useState(props.name);
  const [agents, setAgents] = useState<Agent[]>(() =>
    props.agents.map((a) => ({
      ...a,
      tools: [...a.tools],
      skills: a.skills.map((s) => ({ ...s })),
      mcp: [...(a.mcp ?? [])],
      territory: { ...a.territory },
      // Родитель хранится по имени (API принимает `parent`); из id выводим имя.
      parent: a.parent_id != null
        ? props.agents.find((p) => p.id === a.parent_id)?.name ?? null
        : (a.parent ?? null),
    })),
  );
  const [saving, setSaving] = useState(false);
  // Черновик нового инструмента — у каждого агента свой (по индексу в списке).
  const [toolDrafts, setToolDrafts] = useState<Record<number, string>>({});
  const toolDraft = (index: number) => toolDrafts[index] ?? '';
  const setToolDraft = (index: number, value: string) =>
    setToolDrafts((prev) => ({ ...prev, [index]: value }));

  const patchAgent = (index: number, patch: Partial<Agent>) => {
    setAgents((prev) => prev.map((a, i) => (i === index ? { ...a, ...patch } : a)));
  };

  const addTool = (index: number) => {
    const tool = toolDraft(index).trim();
    if (!tool) return;
    patchAgent(index, {
      tools: agents[index].tools.includes(tool)
        ? agents[index].tools
        : [...agents[index].tools, tool],
    });
    setToolDraft(index, '');
  };

  const removeTool = (index: number, tool: string) => {
    patchAgent(index, { tools: agents[index].tools.filter((t) => t !== tool) });
  };

  const addAgent = () => {
    setAgents((prev) => [...prev, emptyAgent(`folder-${prev.length + 1}`)]);
  };

  const removeAgent = (index: number) => {
    setAgents((prev) => prev.filter((_, i) => i !== index));
  };

  // Включение/выключение скилла каталога на агенте.
  const toggleSkill = (agentIndex: number, item: CatalogItem, enabled: boolean) => {
    setAgents((prev) =>
      prev.map((a, i) => {
        if (i !== agentIndex) return a;
        const existing = a.skills.filter((c) => c.name !== item.name);
        const next: AgentCapability[] = enabled
          ? [...existing, { name: item.name }]
          : existing;
        return { ...a, skills: next };
      }),
    );
  };

  // Включение/выключение MCP-сервера каталога на агенте.
  const toggleMcp = (agentIndex: number, name: string, enabled: boolean) => {
    setAgents((prev) =>
      prev.map((a, i) => {
        if (i !== agentIndex) return a;
        const existing = (a.mcp ?? []).filter((n) => n !== name);
        return { ...a, mcp: enabled ? [...existing, name] : existing };
      }),
    );
  };

  const save = async () => {
    setSaving(true);
    try {
      const payloadAgents = agents.map((a) => ({
        name: a.name,
        description: a.description,
        tools: a.tools,
        max_iterations: a.max_iterations,
        llm_id: a.llm_id ?? null,
        parent: a.parent ?? null,
        skills: a.skills,
        listen_user_id: a.listen_user_id ?? null,
        mcp: a.mcp ?? [],
      }));
      await agentSetApi.update(setId, name, payloadAgents);
      toaster.show({ message: t('agentSets.saved'), intent: 'success' });
      onSaved();
    } catch {
      toaster.show({ message: t('agentSets.saveFailed'), intent: 'danger' });
    } finally {
      setSaving(false);
    }
  };

  // Скиллы каталога у одного агента: отмеченные — данные ему.
  const skillBlock = (ai: number, items: CatalogItem[], label: string) => {
    if (items.length === 0) {
      return <div className="text-xs text-muted-foreground">{t('agentSets.catalogEmpty', { label })}</div>;
    }
    return (
      <div className="space-y-1">
        <div className="text-xs font-medium text-muted-foreground">{label}</div>
        {items.map((item) => {
          const given = agents[ai].skills.find((c) => c.name === item.name);
          return (
            <label key={item.name} className="flex items-center gap-2 text-xs">
              <input
                type="checkbox"
                checked={Boolean(given)}
                onChange={(e) => toggleSkill(ai, item, e.target.checked)}
              />
              <span className="w-32 truncate">{item.name}</span>
            </label>
          );
        })}
      </div>
    );
  };

  // MCP-серверы каталога у одного агента.
  const mcpBlock = (ai: number) => {
    if (mcpServers.length === 0) {
      return <div className="text-xs text-muted-foreground">{t('agentSets.mcpCatalogEmpty')}</div>;
    }
    const given = agents[ai].mcp ?? [];
    return (
      <div className="space-y-1">
        <div className="text-xs font-medium text-muted-foreground">{t('agentSets.mcpServers')}</div>
        {mcpServers.map((server) => (
          <label key={server.id} className="flex items-center gap-2 text-xs">
            <input
              type="checkbox"
              aria-label={`MCP ${server.name}`}
              checked={given.includes(server.name)}
              onChange={(e) => toggleMcp(ai, server.name, e.target.checked)}
            />
            <span className="w-32 truncate">{server.name}</span>
            <span className="text-muted-foreground">{server.transport}</span>
          </label>
        ))}
      </div>
    );
  };

  return (
    <div className="space-y-2.5">
      <div className="flex items-center gap-2">
        <Input value={name} onChange={(e) => setName(e.target.value)} className="max-w-xs" />
        <Button onClick={save} disabled={saving}>
          {t('agentSets.saveSet')}
        </Button>
      </div>

      {agents.map((agent, i) => {
        const parentOptions = agents
          .map((a) => a.name)
          .filter((n) => n !== agent.name);
        return (
          <Card key={i}>
            <div className="flex items-center gap-2">
              <Input
                className="max-w-52"
                value={agent.name}
                onChange={(e) => patchAgent(i, { name: e.target.value })}
                placeholder={t('agentSets.agentFolderPlaceholder')}
              />
              <Select
                className="max-w-44"
                value={agent.parent ?? ''}
                onChange={(e) => patchAgent(i, { parent: e.target.value || null })}
              >
                <option value="">{t('agentSets.noParent')}</option>
                {parentOptions.map((n) => (
                  <option key={n} value={n}>
                    {n}
                  </option>
                ))}
              </Select>
              <Select
                className="max-w-52"
                value={agent.llm_id != null ? String(agent.llm_id) : ''}
                onChange={(e) =>
                  patchAgent(i, { llm_id: e.target.value ? Number(e.target.value) : null })
                }
                title={t('agentSets.llmConnection')}
              >
                <option value="">{t('agentSets.defaultLlm')}</option>
                {connections.map((c) => (
                  <option key={c.id} value={String(c.id)}>
                    {c.name}
                  </option>
                ))}
              </Select>
              <Select
                className="max-w-44"
                value={agent.listen_user_id != null ? String(agent.listen_user_id) : ''}
                onChange={(e) =>
                  patchAgent(i, {
                    listen_user_id: e.target.value ? Number(e.target.value) : null,
                  })
                }
                title={t('agentSets.chatUserTooltip')}
              >
                <option value="">{t('agentSets.noListener')}</option>
                {users
                  .filter((u) => u.kind === 'human')
                  .map((u) => (
                    <option key={u.id} value={String(u.id)}>
                      @{u.name}
                    </option>
                  ))}
              </Select>
              <Button variant="ghost" size="sm" onClick={() => removeAgent(i)}>
                {t('agentSets.deleteAgent')}
              </Button>
            </div>
            <CardMeta>{t('agentSets.territory')} {agent.territory.folder || t('agentSets.root')}</CardMeta>
            {agent.territory.excludes.length > 0 && (
              <CardMeta>
                {t('agentSets.except')}{' '}
                {agent.territory.excludes.map((e) => (
                  <Badge key={e} variant="warn">
                    {e}
                  </Badge>
                ))}
              </CardMeta>
            )}
            <div className="mt-2">
              <textarea
                className="min-h-[44px] w-full rounded-lg border border-input px-3 py-2 text-base md:text-sm bg-transparent outline-none placeholder:text-muted-foreground focus-visible:ring-1 focus-visible:ring-ring"
                placeholder={t('agentSets.agentRulesPlaceholder')}
                value={agent.description}
                onChange={(e) => patchAgent(i, { description: e.target.value })}
              />
            </div>
            <div className="mt-2">
              <div className="mb-1 flex items-center gap-2">
                <span className="text-xs font-medium text-muted-foreground">{t('agentSets.tools')}</span>
                <Input
                  className="h-7 max-w-60 text-xs md:text-xs"
                  placeholder={t('agentSets.toolNamePlaceholder')}
                  value={toolDraft(i)}
                  onChange={(e) => setToolDraft(i, e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') addTool(i);
                  }}
                />
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => addTool(i)}
                  disabled={!toolDraft(i).trim()}
                >
                  {t('agentSets.add')}
                </Button>
              </div>
              {agent.tools.length === 0 ? (
                <div className="text-xs text-muted-foreground">{t('agentSets.noTools')}</div>
              ) : (
                <div className="flex flex-wrap gap-1.5">
                  {agent.tools.map((tool) => (
                    <span
                      key={tool}
                      className="inline-flex items-center gap-1.5 rounded-md border border-input bg-muted/40 px-2 py-0.5 text-xs text-foreground"
                    >
                      {tool}
                      <button
                        className="text-muted-foreground hover:text-destructive"
                        title={t('agentSets.deleteTool')}
                        onClick={() => removeTool(i, tool)}
                      >
                        ×
                      </button>
                    </span>
                  ))}
                </div>
              )}
            </div>
            <div className="mt-2 grid grid-cols-1 gap-4 sm:grid-cols-2">
              {skillBlock(i, skills, t('agentSets.skills'))}
              {mcpBlock(i)}
            </div>
          </Card>
        );
      })}

      <Button variant="outline" onClick={addAgent}>
        {t('agentSets.addAgent')}
      </Button>
    </div>
  );
});