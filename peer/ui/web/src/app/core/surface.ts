/** `?surface=mobile` is set by the Android/desktop shells when the UI runs inside the phone app. */
export const MOBILE_SURFACE = new URLSearchParams(window.location.search).get('surface') === 'mobile';
