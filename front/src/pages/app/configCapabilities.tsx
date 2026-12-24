import { observer } from 'mobx-react-lite';
import { useLocation } from 'react-router-dom';
import { Page } from '@/components/core/Page';
import {
  CapabilityEditor,
  type CapabilityKind,
} from '@/components/project/CapabilityEditor';
import { catalogApi, Shortcut, Skill } from '@/models/project';
import type { CatalogItem } from '@/models/project';
import { useQuery } from '@/utils/mobx';
import { useLoad } from '@/utils/useLoad';

/** Страницы каталога под Config: вид записи (skills/shortcuts) — из
 *  пути (/config/skills, /config/shortcuts), как в capabilityHistory. */
const ConfigCapabilitiesPage = observer(() => {
  const kind = useLocation().pathname.split('/')[2] as CapabilityKind;
  const [skills] = useQuery(Skill, { autoupdate: true });
  const [shortcuts] = useQuery(Shortcut, { autoupdate: true });
  // Не загрузились «Удалённые» — список просто без них.
  const { data: deleted, reload: reloadDeleted } = useLoad(() => catalogApi.deleted<CatalogItem>(kind), [kind]);

  const reload = () => {
    skills.shadowLoad();
    shortcuts.shadowLoad();
    void reloadDeleted();
  };

  const query = kind === 'shortcuts' ? shortcuts : skills;

  return (
    <Page queries={[query]} className="h-full">
      <CapabilityEditor
        key={kind}
        kind={kind}
        items={query.items}
        deleted={deleted ?? []}
        onChanged={reload}
      />
    </Page>
  );
});

export default ConfigCapabilitiesPage;
