import type { Meta, StoryObj } from '@storybook/react';
import { useState } from 'react';
import { NameForm } from '@/components/core/NameForm';
import { ListWithDetails, SideList, SideSection, SideTitle } from '@/components/core/SideList';

const ITEMS = [
  { id: 1, name: 'Первая запись' },
  { id: 2, name: 'Вторая запись' },
];

const Demo = ({ items }: { items: typeof ITEMS }) => {
  const [selectedId, setSelectedId] = useState<number | null>(items[0]?.id ?? null);
  return (
    <div className="h-96 border border-border">
      <ListWithDetails
        list={
          <SideList
            label="Записи"
            items={items}
            selectedId={selectedId}
            onSelect={setSelectedId}
            testId={(item) => `item-${item.id}`}
            empty="Записей нет"
            header={
              <SideSection>
                <NameForm label="Имя новой записи" button="Создать" onSubmit={async () => true} />
              </SideSection>
            }
          >
            {(item) => <SideTitle>{item.name}</SideTitle>}
          </SideList>
        }
      >
        <NameForm label="Имя" button="Переименовать" current="Первая запись" onSubmit={async () => true} />
      </ListWithDetails>
    </div>
  );
};

const meta: Meta<typeof Demo> = { title: 'Core/SideList', component: Demo };
export default meta;

export const Items: StoryObj<typeof Demo> = { args: { items: ITEMS } };
export const Empty: StoryObj<typeof Demo> = { args: { items: [] } };
