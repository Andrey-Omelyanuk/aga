import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Select } from '@/components/ui/select';
import { EmptyState } from '@/components/ui/tabs';
import { mcpApi, type McpServer, type McpToolInfo } from '@/models/project';
import { errorText, useAction } from '@/utils/useAction';
import { ConnectionCard, ConnectionForm, emptyKey, KeyField, keyPatch } from './connection';

export interface McpListProps {
  servers: McpServer[];
  onChanged: () => void;
  /** Создание, правка и удаление серверов — только админу. */
  canEdit?: boolean;
}

interface McpFormProps {
  /** Сервер, который правим; нет — добавляем новый. */
  server?: McpServer;
  onSaved: () => void;
  onCancel?: () => void;
}

const draftOf = (server?: McpServer) => ({
  name: server?.name ?? '',
  transport: server?.transport === 'stdio' ? ('stdio' as const) : ('http' as const),
  url: server?.url ?? '',
  command: server?.command ?? '',
  ...emptyKey,
});
type McpDraft = Omit<ReturnType<typeof draftOf>, 'transport'> & { transport: 'http' | 'stdio' };

/** Имя, транспорт и его адрес (url или команда), ключ — у http. */
const McpForm = ({ server, onSaved, onCancel }: McpFormProps) => {
  const { t } = useTranslation();
  const { act } = useAction();
  const [draft, setDraft] = useState<McpDraft>(() => draftOf(server));
  const change = (patch: Partial<McpDraft>) => setDraft((d) => ({ ...d, ...patch }));
  const isHttp = draft.transport === 'http';
  const hasKey = server?.has_api_key ?? false;

  const payload = {
    name: draft.name.trim(),
    transport: draft.transport,
    url: isHttp ? draft.url.trim() : '',
    command: isHttp ? '' : draft.command.trim(),
    // Ключ — только у http: при смене на stdio заданный ключ удаляется.
    ...(isHttp ? keyPatch(draft) : hasKey && { api_key: '' }),
  };

  const save = async () => {
    const done = server
      ? await act(() => mcpApi.update(server.id, payload), 'config.mcpServerSaved', 'config.mcpServerSaveFailed')
      : await act(() => mcpApi.create(payload), 'config.mcpServerAdded', 'config.mcpServerAddFailed');
    if (!done) return;
    setDraft(draftOf(server));
    onSaved();
  };

  return (
    <ConnectionForm
      button={t(server ? 'config.save' : 'config.addServer')}
      ready={!!payload.name && !!(payload.url || payload.command)}
      onSubmit={save}
      onCancel={onCancel}
    >
      <Input
        placeholder={t('config.name')}
        value={draft.name}
        onChange={(e) => change({ name: e.target.value })}
        className="max-w-40"
      />
      <Select
        className="max-w-28"
        value={draft.transport}
        onChange={(e) => change({ transport: e.target.value as McpDraft['transport'] })}
        title={`${t('config.httpTransport')}; ${t('config.stdioTransport')}`}
      >
        <option value="http">http</option>
        <option value="stdio">stdio</option>
      </Select>
      {isHttp ? (
        <>
          <Input
            placeholder={t('config.urlPlaceholder')}
            value={draft.url}
            onChange={(e) => change({ url: e.target.value })}
            className="max-w-64"
          />
          <KeyField draft={draft} onChange={change} isSet={hasKey} placeholder={t('config.accessKeyBearer')} />
        </>
      ) : (
        <Input
          placeholder={t('config.commandPlaceholder')}
          value={draft.command}
          onChange={(e) => change({ command: e.target.value })}
          className="max-w-md"
        />
      )}
    </ConnectionForm>
  );
};

/** Каталог MCP-серверов: создание, правка, удаление и проверка http-сервера
 *  (подключение и список его инструментов). stdio-сервер запускается только в
 *  воркстейшне агента — отсюда не проверяется. Менять каталог может только
 *  админ (`canEdit`). */
export const McpList = observer(({ servers, onChanged, canEdit = false }: McpListProps) => {
  const { t } = useTranslation();
  const { act } = useAction();
  /** Итог проверки: инструменты сервера или текст ошибки. */
  const [checked, setChecked] = useState<Record<number, McpToolInfo[] | string>>({});

  const remove = async (id: number) => {
    if (await act(() => mcpApi.remove(id), 'config.mcpServerDeleted', 'config.mcpServerDeleteFailed')) onChanged();
  };
  const check = async (id: number) => {
    const result = await mcpApi.tools(id).catch((e) => errorText(e) || t('config.serverUnavailable'));
    setChecked((c) => ({ ...c, [id]: result }));
  };

  return (
    <div>
      <div className="mb-4">
        {canEdit ? (
          <McpForm onSaved={onChanged} />
        ) : (
          <p className="text-sm text-muted-foreground">{t('config.adminOnly')}</p>
        )}
      </div>

      {servers.length === 0 && <EmptyState>{t('config.noMcpServers')}</EmptyState>}
      {servers.map((s) => {
        const result = checked[s.id];
        return (
          <ConnectionCard
            key={s.id}
            name={s.name}
            mark={<span className="ml-2 text-xs font-normal text-muted-foreground">· {s.transport}</span>}
            hasKey={s.has_api_key}
            canEdit={canEdit}
            onRemove={() => remove(s.id)}
            form={(close) => (
              <McpForm
                server={s}
                onCancel={close}
                onSaved={() => {
                  close();
                  onChanged();
                }}
              />
            )}
            actions={
              s.transport === 'http' && (
                <Button variant="outline" size="sm" onClick={() => void check(s.id)}>
                  {t('config.check')}
                </Button>
              )
            }
          >
            <div>
              {s.transport === 'stdio' ? `${t('config.command')} ${s.command}` : `${t('config.url')} ${s.url}`}
            </div>
            {typeof result === 'string' && (
              <div className="text-destructive">
                {t('config.error')} {result}
              </div>
            )}
            {Array.isArray(result) && (
              <div>
                {t('config.toolsCount')} ({result.length}):{' '}
                {result.map((tool) => (
                  <span key={tool.name} className="mr-2 font-mono" title={tool.description}>
                    {tool.name}
                  </span>
                ))}
              </div>
            )}
          </ConnectionCard>
        );
      })}
    </div>
  );
});
