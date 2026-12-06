import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Page } from '@/components/core/Page';
import { AgentList, canConfigure } from '@/components/project/AgentList';
import { AgentEditor } from '@/components/project/AgentEditor';
import { Agent, Llm, McpServer, Skill } from '@/models/project';
import { User } from '@/models/core';
import me from '@/services/me';
import { useQuery } from '@/utils/mobx';

/** Агенты: слева список (пользователь, включён ли, кратко настройки) с
 *  выключателем, справа — настройки выбранного; менять их может пользователь
 *  агента, а агента бота — админ. */
const AgentsPage = observer(() => {
  const { t } = useTranslation();
  const [agents] = useQuery(Agent, { autoupdate: true });
  const [users] = useQuery(User, { autoupdate: true });
  const [skills] = useQuery(Skill, { autoupdate: true });
  const [connections] = useQuery(Llm, { autoupdate: true });
  const [mcpServers] = useQuery(McpServer, { autoupdate: true });
  const [selectedId, setSelectedId] = useState<number | null>(null);

  const reload = () => {
    agents.shadowLoad();
    users.shadowLoad();
  };

  const selected = agents.items.find((a) => a.id === selectedId) ?? null;

  return (
    <Page queries={[agents, users, skills, connections, mcpServers]}>
      <div className="grid grid-cols-1 gap-3 sm:gap-5 lg:grid-cols-[minmax(0,380px)_1fr]">
        <AgentList
          agents={agents.items}
          users={users.items}
          selectedId={selectedId}
          onSelect={setSelectedId}
          onChanged={reload}
          isAdmin={me.is_admin}
          meId={me.user?.id ?? null}
        />
        <div>
          {selected ? (
            <AgentEditor
              // Выключатель в списке меняет агента — форма перечитывает его.
              key={`${selected.id}-${selected.enabled}`}
              agent={selected}
              users={users.items}
              skills={skills.items}
              connections={connections.items}
              mcpServers={mcpServers.items}
              canEdit={canConfigure(selected.user_id, users.items, me.is_admin, me.user?.id ?? null)}
              onSaved={reload}
            />
          ) : (
            <div className="p-10 text-muted-foreground">{t('agents.selectAgent')}</div>
          )}
        </div>
      </div>
    </Page>
  );
});

export default AgentsPage;
