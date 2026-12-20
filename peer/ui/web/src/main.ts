import { bootstrapApplication } from '@angular/platform-browser';
import { appConfig } from './app/app.config';
import { App } from './app/app';
import { MOBILE_SURFACE } from './app/core/surface';

if (MOBILE_SURFACE) {
  // Inside the phone app: no pinch zoom, respect notches.
  document.documentElement.classList.add('mobile-surface');
  document.querySelector('meta[name="viewport"]')?.setAttribute('content',
    'width=device-width, initial-scale=1, maximum-scale=1, user-scalable=no, viewport-fit=cover, interactive-widget=resizes-content');
}

bootstrapApplication(App, appConfig).catch((err) => console.error(err));
