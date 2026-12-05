import { Model, model, field, id, NUMBER, STRING } from 'mobx-model-ui';
import { api } from '@/services/http-adapter';

/** Проект — git-репозиторий; ведёт его команда (team_id). */
@api('projects')
@model
export class Project extends Model {
  @id(NUMBER()) id!: number;
  @field(STRING()) git_url!: string;
  @field(NUMBER()) team_id: number | null = null;
}
