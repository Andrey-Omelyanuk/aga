import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Page } from '@/components/core/Page';
import { AgentSetList } from '@/components/project/AgentSetList';
import { AgentSetEditor } from '@/components/project/AgentSetEditor';
import { AgentSet, Llm, McpServer, Skill } from '@/models/project';
import { User } from '@/models/core';
import { useQuery } from '@/utils/mobx';

const AgentSetsPage = observer(() => {
  const { t } = useTranslation();
  const [agentSets] = useQuery(AgentSet, { autoupdate: true });
  const [skills] = useQuery(Skill, { autoupdate: true });
  const [connections] = useQuery(Llm, { autoupdate: true });
  const [users] = useQuery(User, { autoupdate: true });
  const [mcpServers] = useQuery(McpServer, { autoupdate: true });
  const [selectedId, setSelectedId] = useState<number | null>(null);

  const reload = () => {
    agentSets.shadowLoad();
    skills.shadowLoad();
    connections.shadowLoad();
    users.shadowLoad();
    mcpServers.shadowLoad();
  };

  const selected = agentSets.items.find((s) => s.id === selectedId) ?? null;

  return (
    <Page queries={[agentSets, skills, connections, users, mcpServers]}>
      <div className="grid grid-cols-1 gap-3 sm:gap-5 lg:grid-cols-[minmax(0,380px)_1fr]">
        <AgentSetList
          sets={agentSets.items}
          selectedId={selectedId}
          onSelect={setSelectedId}
          onChanged={reload}
        />
        <div>
          {selected ? (
            <AgentSetEditor
              key={selected.id}
              setId={selected.id}
              name={selected.name}
              agents={selected.agents}
              skills={skills.items}
              connections={connections.items}
              users={users.items}
              mcpServers={mcpServers.items}
              onSaved={reload}
            />
          ) : (
            <div className="p-10 text-muted-foreground">
              {t('agentSets.selectSet')}
            </div>
          )}
        </div>
      </div>
    </Page>
  );
});

export default AgentSetsPage;