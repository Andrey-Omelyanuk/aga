import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { EmptyState, Tabs } from '@/components/ui/tabs';
import { ConfirmButton } from '@/components/ui/ConfirmButton';
import { NameForm } from '@/components/core/NameForm';
import { ListWithDetails, SideList, SideSection, SideTitle } from '@/components/core/SideList';
import { Link } from 'react-router-dom';
import { useAction } from '@/utils/useAction';
import { useSelectedId } from '@/utils/useSelectedId';
import { Markdown } from '@/components/core/Markdown';
import { cn } from '@/lib/utils';
import { catalogApi, type CatalogItem } from '@/models/project';

export type CapabilityKind = 'skills' | 'shortcuts';

/** Ключи подписей: у сокращений свои — они не «способности». */
const TEXTS = {
  skills: {
    title: 'navigation.skills',
    created: 'config.skillCreated',
    createFailed: 'config.skillCreateFailed',
    deleted: 'config.skillDeleted',
    deleteFailed: 'config.skillDeleteFailed',
    confirmTitle: 'config.confirmDeleteSkillTitle',
    confirmMessage: 'config.confirmDeleteSkillMessage',
    newLabel: 'config.newSkill',
    contentPlaceholder: 'config.skillContentPlaceholder',
  },
  shortcuts: {
    title: 'navigation.shortcuts',
    created: 'config.shortcutCreated',
    createFailed: 'config.shortcutCreateFailed',
    deleted: 'config.shortcutDeleted',
    deleteFailed: 'config.shortcutDeleteFailed',
    confirmTitle: 'config.confirmDeleteShortcutTitle',
    confirmMessage: 'config.confirmDeleteShortcutMessage',
    newLabel: 'config.newShortcut',
    contentPlaceholder: 'config.shortcutContentPlaceholder',
  },
};

export interface CapabilityEditorProps {
  kind: CapabilityKind;
  items: CatalogItem[];
  deleted: CatalogItem[];
  onChanged: () => void;
}

const textareaClass =
  'min-h-[44px] w-full rounded-lg border border-input px-3 py-2 text-base md:text-sm bg-transparent outline-none placeholder:text-muted-foreground focus-visible:ring-1 focus-visible:ring-ring';

// Страница во всю высоту (fullBleed): деталь занимает правую колонку и
// прокручивается внутри неё; на узком экране редактор — на большую часть экрана.
const detailClass = 'flex h-[70dvh] flex-col lg:h-[calc(100dvh-3rem)]';

/** Редактор выбранной записи справа: правка/просмотр содержимого и сохранение. */
interface CapabilityDetailProps {
  kind: CapabilityKind;
  item: CatalogItem;
  onChanged: () => void;
}

const CapabilityDetail = observer(
  ({ kind, item, onChanged }: CapabilityDetailProps) => {
    const { t } = useTranslation();
    const [name, setName] = useState(item.name);
    const [content, setContent] = useState(item.content);
    const [mode, setMode] = useState<'edit' | 'view'>('edit');
    const { act, busy } = useAction();

    const save = async () => {
      const trimmedName = name.trim();
      if (!trimmedName) return;
      const update = () => catalogApi.update(kind, item.id, trimmedName, content);
      if (await act(update, 'config.changesSaved', 'config.saveFailed')) onChanged();
    };

    return (
      <Card className={cn(detailClass, 'mb-0 max-w-3xl')}>
        <div className="mb-3 flex items-center gap-2">
          <Input className="min-w-0" value={name} onChange={(e) => setName(e.target.value)} />
          <Button
            variant="outline"
            size="sm"
            disabled={busy || !name.trim()}
            onClick={() => void save()}
          >
            {t('config.save')}
          </Button>
        </div>

        <div className="mb-2 flex items-center justify-between gap-2">
          <span className="text-sm font-medium text-foreground">{t('config.content')}</span>
          <Tabs
            tabs={[
              { value: 'edit', label: t('config.editTab') },
              { value: 'view', label: t('config.viewTab') },
            ]}
            value={mode}
            onChange={setMode}
          />
        </div>
        <div className="flex-1 overflow-auto">
          {mode === 'view' ? (
            content.trim() ? (
              <Markdown content={content} />
            ) : (
              <EmptyState>{t('config.contentEmpty')}</EmptyState>
            )
          ) : (
            <textarea
              className={cn(textareaClass, 'h-full min-h-[300px]')}
              placeholder={t(TEXTS[kind].contentPlaceholder)}
              value={content}
              onChange={(e) => setContent(e.target.value)}
            />
          )}
        </div>
      </Card>
    );
  },
);

/** Редактор каталога способностей: слева список записей (создание, выбор,
 *  удаление с подтверждением, переход к истории, «Удалённые»), справа —
 *  редактор выбранной записи (правка/просмотр, сохранение). */
export const CapabilityEditor = observer(({ kind, items, deleted, onChanged }: CapabilityEditorProps) => {
  const { t } = useTranslation();
  const texts = TEXTS[kind];
  const { act, busy } = useAction();
  const [chosenId, setChosenId] = useSelectedId(`/config/${kind}`);
  const chosen = items.find((item) => item.id === chosenId);
  // Не выбрана или уже удалена — рядом со списком открыта первая.
  const selected = chosen ?? items[0];

  const run = async (action: () => Promise<unknown>, ok: string, fail: string) => {
    const done = await act(action, ok, fail);
    if (done) onChanged();
    return done;
  };
  const historyLink = (item: CatalogItem) => (
    <Link to={`/${kind}/${item.id}/history`} className="link shrink-0 text-xs">
      {t('config.history')}
    </Link>
  );

  return (
    <ListWithDetails
      open={chosen !== undefined}
      onBack={() => setChosenId(null)}
      list={
        <SideList
          label={t(texts.title)}
          className="md:w-72"
          items={items}
          selectedId={selected?.id ?? null}
          onSelect={setChosenId}
          testId={(item) => `capability-${item.id}`}
          empty={t('config.catalogEmpty')}
          header={
            <SideSection>
              <div className="text-xs font-medium text-muted-foreground">{t(texts.newLabel)}</div>
              <NameForm
                label={t('config.namePlaceholder')}
                button={t('config.create')}
                onSubmit={(name) => run(() => catalogApi.create(kind, name), texts.created, texts.createFailed)}
              />
            </SideSection>
          }
          actions={(item) => (
            <>
              {historyLink(item)}
              <ConfirmButton
                variant="ghost"
                size="sm"
                className="shrink-0"
                disabled={busy}
                name={item.name}
                dialogTitle={t(texts.confirmTitle)}
                dialogMessage={t(texts.confirmMessage, { name: item.name })}
                onConfirm={() => run(() => catalogApi.remove(kind, item.id), texts.deleted, texts.deleteFailed)}
              >
                {t('config.delete')}
              </ConfirmButton>
            </>
          )}
          footer={
            deleted.length > 0 && (
              <div className="space-y-1 border-t border-border p-2 text-xs text-muted-foreground">
                <div className="font-medium">{t('config.deleted')}</div>
                {deleted.map((item) => (
                  <div key={item.id} className="flex items-center gap-2">
                    <span className="line-through">{item.name}</span>
                    {historyLink(item)}
                  </div>
                ))}
              </div>
            )
          }
        >
          {(item) => <SideTitle>{item.name}</SideTitle>}
        </SideList>
      }
    >
      {selected ? (
        <div data-testid={`capability-details-${selected.id}`}>
          <CapabilityDetail key={selected.id} kind={kind} item={selected} onChanged={onChanged} />
        </div>
      ) : (
        <EmptyState>{t('config.selectItemToEdit')}</EmptyState>
      )}
    </ListWithDetails>
  );
});
