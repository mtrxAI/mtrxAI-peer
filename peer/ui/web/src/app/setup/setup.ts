import { Component, computed, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MatCardModule } from '@angular/material/card';
import { MatButtonModule } from '@angular/material/button';
import { MatButtonToggleModule } from '@angular/material/button-toggle';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatSelectModule } from '@angular/material/select';
import { MatCheckboxModule } from '@angular/material/checkbox';
import { MatIconModule } from '@angular/material/icon';
import { StatusStore } from '../core/status.store';
import { Notify } from '../core/notify';
import { post } from '../core/api';
import { errMsg } from '../core/api';
import { displayClusterName } from '../core/format';
import { ClusterJoinForm } from '../shared/cluster-join-form';
import { ServerPicker } from '../shared/server-picker';

const FALLBACK_PUBLIC = ['africa', 'americas', 'antarctica', 'asia', 'europe', 'oceania'].map((n) => ({ name: n, continent: n }));

/** First-run wizard: account → clusters → (optional) local LLM servers. */
@Component({
  selector: 'app-setup',
  imports: [FormsModule, MatCardModule, MatButtonModule, MatButtonToggleModule, MatFormFieldModule, MatInputModule, MatSelectModule,
    MatCheckboxModule, MatIconModule, ClusterJoinForm, ServerPicker],
  templateUrl: './setup.html',
  styleUrl: './setup.scss',
})
export class SetupWizard {
  readonly store = inject(StatusStore);
  private notify = inject(Notify);
  readonly steps = this.store.mobile ? ['Account', 'Clusters'] : ['Account', 'Clusters', 'Local models'];
  readonly step = computed(() => this.store.setup()?.step ?? 1);
  readonly mode = computed(() => this.store.lobbyConfig().peer_registration);
  readonly controlled = computed(() => ['invitation', 'invite_only', 'register'].includes(this.mode()));
  readonly publicClusters = computed(() => (this.store.publicClusters().length ? this.store.publicClusters() : FALLBACK_PUBLIC));
  label = displayClusterName;

  // registration form
  hasService: boolean | null = null; // open mode: true = join existing service, false = create
  registered: boolean | null = null; // invite modes
  serviceName = '';
  servicePassword = '';
  email = '';
  peerId = '';
  acceptTerms = false;
  clusterName = 'europe';
  readonly busy = signal(false);
  readonly error = signal('');
  readonly result = signal<{ service_name?: string; peer_id?: string; created_new_service?: boolean } | null>(null);
  readonly betaResult = signal('');

  constructor() {
    if (this.store.mobile && this.step() === 3) void this.finish();
  }

  canRegister(): boolean {
    if (!this.serviceName.trim() || !this.servicePassword.trim()) return false;
    if (this.controlled()) return this.registered === true;
    if (this.hasService === null) return false;
    if (this.hasService === false) return !!this.email.trim() && this.acceptTerms;
    return true;
  }

  async register() {
    this.busy.set(true);
    this.error.set('');
    try {
      const body = this.controlled()
        ? { registered: true, has_existing_service: true, peer_id: this.peerId.trim() || null, service_name: this.serviceName.trim(), service_password: this.servicePassword.trim(), cluster_name: this.clusterName }
        : { has_existing_service: this.hasService === true, service_name: this.serviceName.trim(), service_password: this.servicePassword.trim(),
            contact_email: this.hasService === false ? this.email.trim() : null, terms_accepted: this.acceptTerms, cluster_name: this.clusterName };
      const data = await post('/api/client/register', body);
      this.result.set(data);
      await this.store.refreshSetup();
      await this.store.refreshMemberships();
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.busy.set(false);
    }
  }

  async betaSignup() {
    this.busy.set(true);
    this.error.set('');
    try {
      const d = await post<{ message?: string }>('/api/client/beta-signup', { email: this.email.trim(), service_name: this.serviceName.trim(), service_password: this.servicePassword.trim(), terms_accepted: this.acceptTerms });
      this.betaResult.set(d.message || 'Your request has been submitted.');
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.busy.set(false);
    }
  }

  async toLocalModels() {
    this.store.setup.update((s) => (s ? { ...s, step: 3 } : s));
    await this.store.refresh();
  }

  async finish() {
    this.busy.set(true);
    this.error.set('');
    try {
      await this.store.completeSetup();
      this.notify.ok('Setup complete. Welcome to mtrxAI');
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.busy.set(false);
    }
  }

  async leave(id: string) {
    await this.notify.run(() => this.store.leaveCluster(id));
  }
}
