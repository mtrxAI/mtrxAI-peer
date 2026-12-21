import{$n as Qr,$t as DG,A as C,Ai as te,An as Ky,Bt as Ut,C as Vt,Ci as qw,Cn as Jn,Cr as Xg,D as gt,E as _n,Ei as sb,En as Kd,Er as Ya,F as Ge$1,Fr as _b,Gn as O2,Gr as fd,Gt as $w,Hn as Np,Hr as cb,Ht as $G,I as In,Ir as _e,Jn as Pe,Jr as g,Jt as B,Kn as OS,Kt as A,Li as vS,Ln as M2,M as tt,Mn as L3,Ni as tx,Nn as LS,Nr as Zw,Oi as ta,Pn as Le$1,Pr as _I,Qn as Qg,Qt as Cb,R as Kt,Ri as vi,S as j,Si as qn,Sn as JT,Sr as XG,T as L$2,U as bn,Vi as xp,Vr as cS,W as de,Wr as er,Xn as Pw,Xr as hC,Yn as Pt,Yr as ge,Yt as BS,Zn as QG,Zr as hd,Zt as CS,_ as At,bn as Ib,ci as m,cr as Tb,di as nb,dn as Fw,ei as ib,gi as pb,hi as ox,in as EI,ir as Se,j as et,ji as ti$1,jn as L$1,lr as Te,ni as je$1,nr as Rt,nt as zn,ot as De$1,pi as oe,pn as GS,pr as Uw,qn as Ow,qr as fx,ri as jr,si as l8,tn as Db,tr as Rb,tt as ze$1,ui as me,un as Fe$1,ur as Tt,v as dt$1,w as ct$1,wr as Xn,x as L$3,xn as JD,xr as Ww,y as et$1,yr as Wb,zi as we$1,zr as as}from"./main-7MO35WG5.js";import{n as Pr,t as Ao}from"./chunk-kr4Snv1w.js";import{n as ke,t as ie}from"./chunk-DwAtjeub.js";import{n as _,t as M}from"./chunk-BlLHwwXQ.js";var o=(function(a){return a[a.START=1]=`START`,a[a.END=2]=`END`,a})(o||{});var L=(function(a){return a[a.ACTIVE=0]=`ACTIVE`,a[a.INACTIVE=1]=`INACTIVE`,a})(L||{});var lt=new g(`_MatSlider`);var Me=new g(`_MatSliderThumb`);var Ve=new g(`_MatSliderRangeThumb`);var Ce=new g(`_MatSliderVisualThumb`);var Ne=(()=>{class a{_cdr=m(hC);_ngZone=m(L$1);_slider=m(lt);_renderer=m(jr);_listenerCleanups;discrete=!1;thumbPosition;valueIndicatorText;_ripple;_knob;_valueIndicatorContainer;_sliderInput;_sliderInputEl;_hoverRippleRef;_focusRippleRef;_activeRippleRef;_isHovered=!1;_isActive=!1;_isValueIndicatorVisible=!1;_hostElement=m(oe).nativeElement;_platform=m(Se);ngAfterViewInit(){let t=this._slider._getInput(this.thumbPosition);t&&(this._ripple.radius=24,this._sliderInput=t,this._sliderInputEl=this._sliderInput._hostElement,this._ngZone.runOutsideAngular(()=>{let e=this._sliderInputEl,i=this._renderer;this._listenerCleanups=[i.listen(e,`pointermove`,this._onPointerMove),i.listen(e,`pointerdown`,this._onDragStart),i.listen(e,`pointerup`,this._onDragEnd),i.listen(e,`pointercancel`,this._onDragEnd),i.listen(e,`pointerleave`,this._onMouseLeave),i.listen(e,`focus`,this._onFocus),i.listen(e,`blur`,this._onBlur)]}))}ngOnDestroy(){this._listenerCleanups?.forEach(t=>t())}_onPointerMove=t=>{if(this._sliderInput._isFocused)return;let e=this._hostElement.getBoundingClientRect(),i=this._slider._isCursorOnSliderThumb(t,e);this._isHovered=i,i?this._showHoverRipple():this._hideRipple(this._hoverRippleRef)};_onMouseLeave=()=>{this._isHovered=!1,this._hideRipple(this._hoverRippleRef)};_onFocus=()=>{this._hideRipple(this._hoverRippleRef),this._showFocusRipple(),this._hostElement.classList.add(`mdc-slider__thumb--focused`)};_onBlur=()=>{this._isActive||this._hideRipple(this._focusRippleRef),this._isHovered&&this._showHoverRipple(),this._hostElement.classList.remove(`mdc-slider__thumb--focused`)};_onDragStart=t=>{t.button===0&&(this._isActive=!0,this._showActiveRipple())};_onDragEnd=()=>{this._isActive=!1,this._hideRipple(this._activeRippleRef),this._sliderInput._isFocused||this._hideRipple(this._focusRippleRef),this._platform.SAFARI&&this._showHoverRipple()};_showHoverRipple(){this._isShowingRipple(this._hoverRippleRef)||(this._hoverRippleRef=this._showRipple({enterDuration:0,exitDuration:0}),this._hoverRippleRef?.element.classList.add(`mat-mdc-slider-hover-ripple`))}_showFocusRipple(){this._isShowingRipple(this._focusRippleRef)||(this._focusRippleRef=this._showRipple({enterDuration:0,exitDuration:0},!0),this._focusRippleRef?.element.classList.add(`mat-mdc-slider-focus-ripple`))}_showActiveRipple(){this._isShowingRipple(this._activeRippleRef)||(this._activeRippleRef=this._showRipple({enterDuration:225,exitDuration:400}),this._activeRippleRef?.element.classList.add(`mat-mdc-slider-active-ripple`))}_isShowingRipple(t){return t?.state===je$1.FADING_IN||t?.state===je$1.VISIBLE}_showRipple(t,e){if(!this._slider.disabled&&(this._showValueIndicator(),this._slider._isRange&&this._slider._getThumb(this.thumbPosition===o.START?o.END:o.START)._showValueIndicator(),!(this._slider._globalRippleOptions?.disabled&&!e)))return this._ripple.launch({animation:this._slider._noopAnimations?{enterDuration:0,exitDuration:0}:t,centered:!0,persistent:!0})}_hideRipple(t){if(t?.fadeOut(),this._isShowingAnyRipple())return;this._slider._isRange||this._hideValueIndicator();let e=this._getSibling();e._isShowingAnyRipple()||(this._hideValueIndicator(),e._hideValueIndicator())}_showValueIndicator(){this._hostElement.classList.add(`mdc-slider__thumb--with-indicator`)}_hideValueIndicator(){this._hostElement.classList.remove(`mdc-slider__thumb--with-indicator`)}_getSibling(){return this._slider._getThumb(this.thumbPosition===o.START?o.END:o.START)}_getValueIndicatorContainer(){return this._valueIndicatorContainer?.nativeElement}_getKnob(){return this._knob.nativeElement}_isShowingAnyRipple(){return this._isShowingRipple(this._hoverRippleRef)||this._isShowingRipple(this._focusRippleRef)||this._isShowingRipple(this._activeRippleRef)}static ɵfac=function(e){return new(e||a)};static ɵcmp=(function(){let t=[`knob`],e=[`valueIndicatorContainer`];function i(r,m){if(r&1&&(ta(0,`div`,2,1)(2,`div`,5)(3,`span`,6),vS(4),fd()()()),r&2){let p=$w();qn(4),Db(p.valueIndicatorText)}}return _e({type:a,selectors:[[`mat-slider-visual-thumb`]],viewQuery:function(m,p){if(m&1&&sb(L3,5)(t,5)(e,5),m&2){let h;Ww(h=qw())&&(p._ripple=h.first),Ww(h=qw())&&(p._knob=h.first),Ww(h=qw())&&(p._valueIndicatorContainer=h.first)}},hostAttrs:[1,`mdc-slider__thumb`,`mat-mdc-slider-visual-thumb`],inputs:{discrete:`discrete`,thumbPosition:`thumbPosition`,valueIndicatorText:`valueIndicatorText`},features:[Rb([{provide:Ce,useExisting:a}])],decls:4,vars:2,consts:[[`knob`,``],[`valueIndicatorContainer`,``],[1,`mdc-slider__value-indicator-container`],[1,`mdc-slider__thumb-knob`],[`matRipple`,``,1,`mat-focus-indicator`,3,`matRippleDisabled`],[1,`mdc-slider__value-indicator`],[1,`mdc-slider__value-indicator-text`]],template:function(m,p){m&1&&(Jn(0,i,5,1,`div`,2),Xg(1,`div`,3,0)(3,`div`,4)),m&2&&(er(p.discrete?0:-1),qn(3),Qg(`matRippleDisabled`,!0))},dependencies:[L3],styles:[`.mat-mdc-slider-visual-thumb .mat-ripple {
  height: 100%;
  width: 100%;
}

.mat-mdc-slider .mdc-slider__tick-marks {
  justify-content: start;
}
.mat-mdc-slider .mdc-slider__tick-marks .mdc-slider__tick-mark--active,
.mat-mdc-slider .mdc-slider__tick-marks .mdc-slider__tick-mark--inactive {
  position: absolute;
  left: 2px;
}
`],encapsulation:2})})()}return a})();var we=(()=>{class a{_ngZone=m(L$1);_cdr=m(hC);_elementRef=m(oe);_dir=m(ox,{optional:!0});_globalRippleOptions=m(Kd,{optional:!0});_trackActive;_thumbs;_input;_inputs;get disabled(){return this._disabled}set disabled(t){this._disabled=t;let e=this._getInput(o.END),i=this._getInput(o.START);e&&(e.disabled=this._disabled),i&&(i.disabled=this._disabled)}_disabled=!1;get discrete(){return this._discrete}set discrete(t){this._discrete=t,this._updateValueIndicatorUIs()}_discrete=!1;get showTickMarks(){return this._showTickMarks}set showTickMarks(t){this._showTickMarks=t,this._hasViewInitialized&&(this._updateTickMarkUI(),this._updateTickMarkTrackUI())}_showTickMarks=!1;get min(){return this._min}set min(t){let e=t==null||isNaN(t)?this._min:t;this._min!==e&&this._updateMin(e)}_min=0;color;disableRipple=!1;_updateMin(t){let e=this._min;this._min=t,this._isRange?this._updateMinRange({old:e,new:t}):this._updateMinNonRange(t),this._onMinMaxOrStepChange()}_updateMinRange(t){let e=this._getInput(o.END),i=this._getInput(o.START),r=e.value,m=i.value;i.min=t.new,e.min=Math.max(t.new,i.value),i.max=Math.min(e.max,e.value),i._updateWidthInactive(),e._updateWidthInactive(),t.new<t.old?this._onTranslateXChangeBySideEffect(e,i):this._onTranslateXChangeBySideEffect(i,e),r!==e.value&&this._onValueChange(e),m!==i.value&&this._onValueChange(i)}_updateMinNonRange(t){let e=this._getInput(o.END);if(e){let i=e.value;e.min=t,e._updateThumbUIByValue(),this._updateTrackUI(e),i!==e.value&&this._onValueChange(e)}}get max(){return this._max}set max(t){let e=t==null||isNaN(t)?this._max:t;this._max!==e&&this._updateMax(e)}_max=100;_updateMax(t){let e=this._max;this._max=t,this._isRange?this._updateMaxRange({old:e,new:t}):this._updateMaxNonRange(t),this._onMinMaxOrStepChange()}_updateMaxRange(t){let e=this._getInput(o.END),i=this._getInput(o.START),r=e.value,m=i.value;e.max=t.new,i.max=Math.min(t.new,e.value),e.min=i.value,e._updateWidthInactive(),i._updateWidthInactive(),t.new>t.old?this._onTranslateXChangeBySideEffect(i,e):this._onTranslateXChangeBySideEffect(e,i),r!==e.value&&this._onValueChange(e),m!==i.value&&this._onValueChange(i)}_updateMaxNonRange(t){let e=this._getInput(o.END);if(e){let i=e.value;e.max=t,e._updateThumbUIByValue(),this._updateTrackUI(e),i!==e.value&&this._onValueChange(e)}}get step(){return this._step}set step(t){let e=isNaN(t)?this._step:t;this._step!==e&&this._updateStep(e)}_step=1;_updateStep(t){this._step=t,this._isRange?this._updateStepRange():this._updateStepNonRange(),this._onMinMaxOrStepChange()}_updateStepRange(){let t=this._getInput(o.END),e=this._getInput(o.START),i=t.value,r=e.value,m=e.value;t.min=this._min,e.max=this._max,t.step=this._step,e.step=this._step,this._platform.SAFARI&&(t.value=t.value,e.value=e.value),t.min=Math.max(this._min,e.value),e.max=Math.min(this._max,t.value),e._updateWidthInactive(),t._updateWidthInactive(),t.value<m?this._onTranslateXChangeBySideEffect(e,t):this._onTranslateXChangeBySideEffect(t,e),i!==t.value&&this._onValueChange(t),r!==e.value&&this._onValueChange(e)}_updateStepNonRange(){let t=this._getInput(o.END);if(t){let e=t.value;t.step=this._step,this._platform.SAFARI&&(t.value=t.value),t._updateThumbUIByValue(),e!==t.value&&this._onValueChange(t)}}displayWith=t=>`${t}`;_tickMarks=[];_noopAnimations=Qr();_resizeObserver=null;_cachedWidth;_cachedLeft;_rippleRadius=24;startValueIndicatorText=``;endValueIndicatorText=``;_endThumbTransform;_startThumbTransform;_isRange=!1;_isRtl=GS(()=>this._dir?.valueSignal()===`rtl`);_hasViewInitialized=!1;_tickMarkTrackWidth=0;_hasAnimation=!1;_resizeTimer=null;_platform=m(Se);constructor(){m(Pt).load(Ky);let t=this._isRtl();O2(()=>{let e=this._isRtl();e!==t&&(t=e,this._isRange?this._onDirChangeRange():this._onDirChangeNonRange(),this._updateTickMarkUI())})}_knobRadius=8;_inputPadding;ngAfterViewInit(){this._platform.isBrowser&&this._updateDimensions();let t=this._getInput(o.END),e=this._getInput(o.START);this._isRange=!!t&&!!e,this._cdr.detectChanges();let i=this._getThumb(o.END);this._rippleRadius=i._ripple.radius,this._inputPadding=this._rippleRadius-this._knobRadius,this._isRange?this._initUIRange(t,e):this._initUINonRange(t),this._updateTrackUI(t),this._updateTickMarkUI(),this._updateTickMarkTrackUI(),this._observeHostResize(),this._cdr.detectChanges()}_initUINonRange(t){t.initProps(),t.initUI(),this._updateValueIndicatorUI(t),this._hasViewInitialized=!0,t._updateThumbUIByValue()}_initUIRange(t,e){t.initProps(),t.initUI(),e.initProps(),e.initUI(),t._updateMinMax(),e._updateMinMax(),t._updateStaticStyles(),e._updateStaticStyles(),this._updateValueIndicatorUIs(),this._hasViewInitialized=!0,t._updateThumbUIByValue(),e._updateThumbUIByValue()}ngOnDestroy(){this._resizeObserver?.disconnect(),this._resizeObserver=null}_onDirChangeRange(){let t=this._getInput(o.END),e=this._getInput(o.START);t._setIsLeftThumb(),e._setIsLeftThumb(),t.translateX=t._calcTranslateXByValue(),e.translateX=e._calcTranslateXByValue(),t._updateStaticStyles(),e._updateStaticStyles(),t._updateWidthInactive(),e._updateWidthInactive(),t._updateThumbUIByValue(),e._updateThumbUIByValue()}_onDirChangeNonRange(){this._getInput(o.END)._updateThumbUIByValue()}_observeHostResize(){typeof ResizeObserver>`u`||!ResizeObserver||this._ngZone.runOutsideAngular(()=>{this._resizeObserver=new ResizeObserver(()=>{this._isActive()||(this._resizeTimer&&clearTimeout(this._resizeTimer),this._onResize())}),this._resizeObserver.observe(this._elementRef.nativeElement)})}_isActive(){return this._getThumb(o.START)._isActive||this._getThumb(o.END)._isActive}_getValue(t=o.END){let e=this._getInput(t);return e?e.value:this.min}_skipUpdate(){return!!(this._getInput(o.START)?._skipUIUpdate||this._getInput(o.END)?._skipUIUpdate)}_updateDimensions(){this._cachedWidth=this._elementRef.nativeElement.offsetWidth,this._cachedLeft=this._elementRef.nativeElement.getBoundingClientRect().left}_setTrackActiveStyles(t){let e=this._trackActive.nativeElement.style;e.left=t.left,e.right=t.right,e.transformOrigin=t.transformOrigin,e.transform=t.transform}_calcTickMarkTransform(t){let e=t*(this._tickMarkTrackWidth/(this._tickMarks.length-1));return`translateX(${this._isRtl()?this._cachedWidth-6-e:e}px)`}_onTranslateXChange(t){this._hasViewInitialized&&(this._updateThumbUI(t),this._updateTrackUI(t),this._updateOverlappingThumbUI(t))}_onTranslateXChangeBySideEffect(t,e){this._hasViewInitialized&&(t._updateThumbUIByValue(),e._updateThumbUIByValue())}_onValueChange(t){this._hasViewInitialized&&(this._updateValueIndicatorUI(t),this._updateTickMarkUI(),this._cdr.detectChanges())}_onMinMaxOrStepChange(){this._hasViewInitialized&&(this._updateTickMarkUI(),this._updateTickMarkTrackUI(),this._cdr.markForCheck())}_onResize(){if(this._hasViewInitialized){if(this._updateDimensions(),this._isRange){let t=this._getInput(o.END),e=this._getInput(o.START);t._updateThumbUIByValue(),e._updateThumbUIByValue(),t._updateStaticStyles(),e._updateStaticStyles(),t._updateMinMax(),e._updateMinMax(),t._updateWidthInactive(),e._updateWidthInactive()}else{let t=this._getInput(o.END);t&&t._updateThumbUIByValue()}this._updateTickMarkUI(),this._updateTickMarkTrackUI(),this._cdr.detectChanges()}}_thumbsOverlap=!1;_areThumbsOverlapping(){let t=this._getInput(o.START),e=this._getInput(o.END);return!t||!e?!1:e.translateX-t.translateX<20}_updateOverlappingThumbClassNames(t){let e=t.getSibling(),i=this._getThumb(t.thumbPosition);this._getThumb(e.thumbPosition)._hostElement.classList.remove(`mdc-slider__thumb--top`),i._hostElement.classList.toggle(`mdc-slider__thumb--top`,this._thumbsOverlap)}_updateOverlappingThumbUI(t){!this._isRange||this._skipUpdate()||this._thumbsOverlap!==this._areThumbsOverlapping()&&(this._thumbsOverlap=!this._thumbsOverlap,this._updateOverlappingThumbClassNames(t))}_updateThumbUI(t){if(this._skipUpdate())return;let e=this._getThumb(t.thumbPosition===o.END?o.END:o.START);e._hostElement.style.transform=`translateX(${t.translateX}px)`}_updateValueIndicatorUI(t){if(this._skipUpdate())return;let e=this.displayWith(t.value);if(this._hasViewInitialized?t._valuetext.set(e):t._hostElement.setAttribute(`aria-valuetext`,e),this.discrete){t.thumbPosition===o.START?this.startValueIndicatorText=e:this.endValueIndicatorText=e;let i=this._getThumb(t.thumbPosition);e.length<3?i._hostElement.classList.add(`mdc-slider__thumb--short-value`):i._hostElement.classList.remove(`mdc-slider__thumb--short-value`)}}_updateValueIndicatorUIs(){let t=this._getInput(o.END),e=this._getInput(o.START);t&&this._updateValueIndicatorUI(t),e&&this._updateValueIndicatorUI(e)}_updateTickMarkTrackUI(){if(!this.showTickMarks||this._skipUpdate())return;let t=this._step&&this._step>0?this._step:1,i=(Math.floor(this.max/t)*t-this.min)/(this.max-this.min);this._tickMarkTrackWidth=(this._cachedWidth-6)*i}_updateTrackUI(t){this._skipUpdate()||(this._isRange?this._updateTrackUIRange(t):this._updateTrackUINonRange(t))}_updateTrackUIRange(t){let e=t.getSibling();if(!e||!this._cachedWidth)return;let i=Math.abs(e.translateX-t.translateX)/this._cachedWidth;t._isLeftThumb&&this._cachedWidth?this._setTrackActiveStyles({left:`auto`,right:`${this._cachedWidth-e.translateX}px`,transformOrigin:`right`,transform:`scaleX(${i})`}):this._setTrackActiveStyles({left:`${e.translateX}px`,right:`auto`,transformOrigin:`left`,transform:`scaleX(${i})`})}_updateTrackUINonRange(t){this._isRtl()?this._setTrackActiveStyles({left:`auto`,right:`0px`,transformOrigin:`right`,transform:`scaleX(${1-t.fillPercentage})`}):this._setTrackActiveStyles({left:`0px`,right:`auto`,transformOrigin:`left`,transform:`scaleX(${t.fillPercentage})`})}_updateTickMarkUI(){if(!this.showTickMarks||!this._cachedWidth||this.step===void 0||this.min===void 0||this.max===void 0)return;let t=this.step>0?this.step:1;this._isRange?this._updateTickMarkUIRange(t):this._updateTickMarkUINonRange(t)}_updateTickMarkUINonRange(t){let e=this._getValue(),i=Math.max(Math.round((e-this.min)/t),0)+1,r=Math.max(Math.round((this.max-e)/t),0)-1;this._isRtl()?i++:r++,this._tickMarks=Array(i).fill(L.ACTIVE).concat(Array(r).fill(L.INACTIVE))}_updateTickMarkUIRange(t){let e=this._getValue(),i=this._getValue(o.START),r=Math.max(Math.round((i-this.min)/t),0),m=Math.max(Math.round((e-i)/t)+1,0),p=Math.max(Math.round((this.max-e)/t),0);this._tickMarks=Array(r).fill(L.INACTIVE).concat(Array(m).fill(L.ACTIVE),Array(p).fill(L.INACTIVE))}_getInput(t){if(t===o.END&&this._input)return this._input;if(this._inputs?.length)return t===o.START?this._inputs.first:this._inputs.last}_getThumb(t){return t===o.END?this._thumbs?.last:this._thumbs?.first}_setTransition(t){this._hasAnimation=!this._platform.IOS&&t&&!this._noopAnimations,this._elementRef.nativeElement.classList.toggle(`mat-mdc-slider-with-animation`,this._hasAnimation)}_isCursorOnSliderThumb(t,e){let i=e.width/2,r=e.x+i,m=e.y+i,p=t.clientX-r,h=t.clientY-m;return Math.pow(p,2)+Math.pow(h,2)<Math.pow(i,2)}static ɵfac=function(e){return new(e||a)};static ɵcmp=(function(){let t=[`trackActive`],e=[`*`];function i(h,v){if(h&1&&Xg(0,`div`),h&2){let u=v.$implicit,C=v.$index,I=$w(3);ti$1(u===0?`mdc-slider__tick-mark--active`:`mdc-slider__tick-mark--inactive`),pb(`transform`,I._calcTickMarkTransform(C))}}function r(h,v){if(h&1&&Fw(0,i,1,4,`div`,8,Ow),h&2){let u=$w(2);Pw(u._tickMarks)}}function m(h,v){if(h&1&&(ta(0,`div`,6,1),Jn(2,r,2,0),fd()),h&2){let u=$w();qn(2),er(u._cachedWidth?2:-1)}}function p(h,v){if(h&1&&Xg(0,`mat-slider-visual-thumb`,7),h&2){let u=$w();Qg(`discrete`,u.discrete)(`thumbPosition`,1)(`valueIndicatorText`,u.startValueIndicatorText)}}return _e({type:a,selectors:[[`mat-slider`]],contentQueries:function(v,u,C){if(v&1&&ib(C,Me,5)(C,Ve,4),v&2){let I;Ww(I=qw())&&(u._input=I.first),Ww(I=qw())&&(u._inputs=I)}},viewQuery:function(v,u){if(v&1&&sb(t,5)(Ce,5),v&2){let C;Ww(C=qw())&&(u._trackActive=C.first),Ww(C=qw())&&(u._thumbs=C)}},hostAttrs:[1,`mat-mdc-slider`,`mdc-slider`],hostVars:12,hostBindings:function(v,u){v&2&&(ti$1(`mat-`+(u.color||`primary`)),Pe(`mdc-slider--range`,u._isRange)(`mdc-slider--disabled`,u.disabled)(`mdc-slider--discrete`,u.discrete)(`mdc-slider--tick-marks`,u.showTickMarks)(`_mat-animation-noopable`,u._noopAnimations))},inputs:{disabled:[2,`disabled`,`disabled`,Le$1],discrete:[2,`discrete`,`discrete`,Le$1],showTickMarks:[2,`showTickMarks`,`showTickMarks`,Le$1],min:[2,`min`,`min`,Wb],color:`color`,disableRipple:[2,`disableRipple`,`disableRipple`,Le$1],max:[2,`max`,`max`,Wb],step:[2,`step`,`step`,Wb],displayWith:`displayWith`},exportAs:[`matSlider`],features:[Rb([{provide:lt,useExisting:a}])],ngContentSelectors:e,decls:9,vars:5,consts:[[`trackActive`,``],[`tickMarkContainer`,``],[1,`mdc-slider__track`],[1,`mdc-slider__track--inactive`],[1,`mdc-slider__track--active`],[1,`mdc-slider__track--active_fill`],[1,`mdc-slider__tick-marks`],[3,`discrete`,`thumbPosition`,`valueIndicatorText`],[3,`class`,`transform`]],template:function(v,u){v&1&&(Rt(),me(0),ta(1,`div`,2),Xg(2,`div`,3),ta(3,`div`,4),Xg(4,`div`,5,0),fd(),Jn(6,m,3,1,`div`,6),fd(),Jn(7,p,1,3,`mat-slider-visual-thumb`,7),Xg(8,`mat-slider-visual-thumb`,7)),v&2&&(qn(6),er(u.showTickMarks?6:-1),qn(),er(u._isRange?7:-1),qn(),Qg(`discrete`,u.discrete)(`thumbPosition`,2)(`valueIndicatorText`,u.endValueIndicatorText))},dependencies:[Ne],styles:[`.mdc-slider__track {
  position: absolute;
  top: 50%;
  transform: translateY(-50%);
  width: 100%;
  pointer-events: none;
  height: var(--%NS%mat-slider-inactive-track-height, 4px);
}

.mdc-slider__track--active,
.mdc-slider__track--inactive {
  display: flex;
  height: 100%;
  position: absolute;
  width: 100%;
}

.mdc-slider__track--active {
  overflow: hidden;
  border-radius: var(--%NS%mat-slider-active-track-shape, var(--%NS%mat-sys-corner-full));
  height: var(--%NS%mat-slider-active-track-height, 4px);
  top: calc((var(--%NS%mat-slider-inactive-track-height, 4px) - var(--%NS%mat-slider-active-track-height, 4px)) / 2);
}

.mdc-slider__track--active_fill {
  border-top-style: solid;
  box-sizing: border-box;
  height: 100%;
  width: 100%;
  position: relative;
  transform-origin: left;
  transition: transform 80ms ease;
  border-color: var(--%NS%mat-slider-active-track-color, var(--%NS%mat-sys-primary));
  border-top-width: var(--%NS%mat-slider-active-track-height, 4px);
}
.mdc-slider--disabled .mdc-slider__track--active_fill {
  border-color: var(--%NS%mat-slider-disabled-active-track-color, var(--%NS%mat-sys-on-surface));
}
[dir=rtl] .mdc-slider__track--active_fill {
  -webkit-transform-origin: right;
  transform-origin: right;
}

.mdc-slider__track--inactive {
  left: 0;
  top: 0;
  opacity: 0.24;
  background-color: var(--%NS%mat-slider-inactive-track-color, var(--%NS%mat-sys-surface-variant));
  height: var(--%NS%mat-slider-inactive-track-height, 4px);
  border-radius: var(--%NS%mat-slider-inactive-track-shape, var(--%NS%mat-sys-corner-full));
}
.mdc-slider--disabled .mdc-slider__track--inactive {
  background-color: var(--%NS%mat-slider-disabled-inactive-track-color, var(--%NS%mat-sys-on-surface));
  opacity: 0.24;
}
.mdc-slider__track--%NS%inactive::before {
  position: absolute;
  box-sizing: border-box;
  width: 100%;
  height: 100%;
  top: 0;
  left: 0;
  border: 1px solid transparent;
  border-radius: inherit;
  content: "";
  pointer-events: none;
}
@media (forced-colors: active) {
  .mdc-slider__track--%NS%inactive::before {
    border-color: CanvasText;
  }
}

.mdc-slider__value-indicator-container {
  bottom: 44px;
  left: 50%;
  pointer-events: none;
  position: absolute;
  transform: var(--%NS%mat-slider-value-indicator-container-transform, translateX(-50%) rotate(-45deg));
}
.mdc-slider__thumb--with-indicator .mdc-slider__value-indicator-container {
  pointer-events: auto;
}

.mdc-slider__value-indicator {
  display: flex;
  align-items: center;
  transform: scale(0);
  transform-origin: var(--%NS%mat-slider-value-indicator-transform-origin, 0 28px);
  transition: transform 100ms cubic-bezier(0.4, 0, 1, 1);
  word-break: normal;
  background-color: var(--%NS%mat-slider-label-container-color, var(--%NS%mat-sys-primary));
  color: var(--%NS%mat-slider-label-label-text-color, var(--%NS%mat-sys-on-primary));
  width: var(--%NS%mat-slider-value-indicator-width, 28px);
  height: var(--%NS%mat-slider-value-indicator-height, 28px);
  padding: var(--%NS%mat-slider-value-indicator-padding, 0);
  opacity: var(--%NS%mat-slider-value-indicator-opacity, 1);
  border-radius: var(--%NS%mat-slider-value-indicator-border-radius, 50% 50% 50% 0);
}
.mdc-slider__thumb--with-indicator .mdc-slider__value-indicator {
  transition: transform 100ms cubic-bezier(0, 0, 0.2, 1);
  transform: scale(1);
}
.mdc-slider__value-indicator::before {
  border-left: 6px solid transparent;
  border-right: 6px solid transparent;
  border-top: 6px solid;
  bottom: -5px;
  content: "";
  height: 0;
  left: 50%;
  position: absolute;
  transform: translateX(-50%);
  width: 0;
  display: var(--%NS%mat-slider-value-indicator-caret-display, none);
  border-top-color: var(--%NS%mat-slider-label-container-color, var(--%NS%mat-sys-primary));
}
.mdc-slider__value-indicator::after {
  position: absolute;
  box-sizing: border-box;
  width: 100%;
  height: 100%;
  top: 0;
  left: 0;
  border: 1px solid transparent;
  border-radius: inherit;
  content: "";
  pointer-events: none;
}
@media (forced-colors: active) {
  .mdc-slider__value-indicator::after {
    border-color: CanvasText;
  }
}

.mdc-slider__value-indicator-text {
  text-align: center;
  width: var(--%NS%mat-slider-value-indicator-width, 28px);
  transform: var(--%NS%mat-slider-value-indicator-text-transform, rotate(45deg));
  font-family: var(--%NS%mat-slider-label-label-text-font, var(--%NS%mat-sys-label-medium-font));
  font-size: var(--%NS%mat-slider-label-label-text-size, var(--%NS%mat-sys-label-medium-size));
  font-weight: var(--%NS%mat-slider-label-label-text-weight, var(--%NS%mat-sys-label-medium-weight));
  line-height: var(--%NS%mat-slider-label-label-text-line-height, var(--%NS%mat-sys-label-medium-line-height));
  letter-spacing: var(--%NS%mat-slider-label-label-text-tracking, var(--%NS%mat-sys-label-medium-tracking));
}

.mdc-slider__thumb {
  -webkit-user-select: none;
  user-select: none;
  display: flex;
  left: -24px;
  outline: none;
  position: absolute;
  height: 48px;
  width: 48px;
  pointer-events: none;
}
.mdc-slider--discrete .mdc-slider__thumb {
  transition: transform 80ms ease;
}
.mdc-slider--disabled .mdc-slider__thumb {
  pointer-events: none;
}

.mdc-slider__thumb--top {
  z-index: 1;
}

.mdc-slider__thumb-knob {
  position: absolute;
  box-sizing: border-box;
  left: 50%;
  top: 50%;
  transform: translate(-50%, -50%);
  border-style: solid;
  width: var(--%NS%mat-slider-handle-width, 20px);
  height: var(--%NS%mat-slider-handle-height, 20px);
  border-width: calc(var(--%NS%mat-slider-handle-height, 20px) / 2) calc(var(--%NS%mat-slider-handle-width, 20px) / 2);
  box-shadow: var(--%NS%mat-slider-handle-elevation, var(--%NS%mat-sys-level1));
  background-color: var(--%NS%mat-slider-handle-color, var(--%NS%mat-sys-primary));
  border-color: var(--%NS%mat-slider-handle-color, var(--%NS%mat-sys-primary));
  border-radius: var(--%NS%mat-slider-handle-shape, var(--%NS%mat-sys-corner-full));
}
.mdc-slider__thumb:hover .mdc-slider__thumb-knob {
  background-color: var(--%NS%mat-slider-hover-handle-color, var(--%NS%mat-sys-primary));
  border-color: var(--%NS%mat-slider-hover-handle-color, var(--%NS%mat-sys-primary));
}
.mdc-slider__thumb--focused .mdc-slider__thumb-knob {
  background-color: var(--%NS%mat-slider-focus-handle-color, var(--%NS%mat-sys-primary));
  border-color: var(--%NS%mat-slider-focus-handle-color, var(--%NS%mat-sys-primary));
}
.mdc-slider--disabled .mdc-slider__thumb-knob {
  background-color: var(--%NS%mat-slider-disabled-handle-color, var(--%NS%mat-sys-on-surface));
  border-color: var(--%NS%mat-slider-disabled-handle-color, var(--%NS%mat-sys-on-surface));
}
.mdc-slider__thumb--top .mdc-slider__thumb-knob, .mdc-slider__thumb--top.mdc-slider__thumb:hover .mdc-slider__thumb-knob, .mdc-slider__thumb--top.mdc-slider__thumb--focused .mdc-slider__thumb-knob {
  border: solid 1px #fff;
  box-sizing: content-box;
  border-color: var(--%NS%mat-slider-with-overlap-handle-outline-color, var(--%NS%mat-sys-on-primary));
  border-width: var(--%NS%mat-slider-with-overlap-handle-outline-width, 1px);
}

.mdc-slider__tick-marks {
  align-items: center;
  box-sizing: border-box;
  display: flex;
  height: 100%;
  justify-content: space-between;
  padding: 0 1px;
  position: absolute;
  width: 100%;
}

.mdc-slider__tick-mark--active,
.mdc-slider__tick-mark--inactive {
  width: var(--%NS%mat-slider-with-tick-marks-container-size, 2px);
  height: var(--%NS%mat-slider-with-tick-marks-container-size, 2px);
  border-radius: var(--%NS%mat-slider-with-tick-marks-container-shape, var(--%NS%mat-sys-corner-full));
}

.mdc-slider__tick-mark--inactive {
  opacity: var(--%NS%mat-slider-with-tick-marks-inactive-container-opacity, 0.38);
  background-color: var(--%NS%mat-slider-with-tick-marks-inactive-container-color, var(--%NS%mat-sys-on-surface-variant));
}
.mdc-slider--disabled .mdc-slider__tick-mark--inactive {
  opacity: var(--%NS%mat-slider-with-tick-marks-inactive-container-opacity, 0.38);
  background-color: var(--%NS%mat-slider-with-tick-marks-disabled-container-color, var(--%NS%mat-sys-on-surface));
}

.mdc-slider__tick-mark--active {
  opacity: var(--%NS%mat-slider-with-tick-marks-active-container-opacity, 0.38);
  background-color: var(--%NS%mat-slider-with-tick-marks-active-container-color, var(--%NS%mat-sys-on-primary));
}

.mdc-slider__input {
  cursor: pointer;
  left: 2px;
  margin: 0;
  height: 44px;
  opacity: 0;
  position: absolute;
  top: 2px;
  width: 44px;
  box-sizing: content-box;
}
.mdc-slider__input.mat-mdc-slider-input-no-pointer-events {
  pointer-events: none;
}
.mdc-slider__input.mat-slider__right-input {
  left: auto;
  right: 0;
}

.mat-mdc-slider {
  display: inline-block;
  box-sizing: border-box;
  outline: none;
  vertical-align: middle;
  cursor: pointer;
  height: 48px;
  margin: 0 8px;
  position: relative;
  touch-action: pan-y;
  width: auto;
  min-width: 112px;
  -webkit-tap-highlight-color: transparent;
}
.mat-mdc-slider.mdc-slider--disabled {
  cursor: auto;
  opacity: 0.38;
}
.mat-mdc-slider.mdc-slider--disabled .mdc-slider__input {
  cursor: auto;
}
.mat-mdc-slider .mdc-slider__thumb,
.mat-mdc-slider .mdc-slider__track--active_fill {
  transition-duration: 0ms;
}
.mat-mdc-slider.mat-mdc-slider-with-animation .mdc-slider__thumb,
.mat-mdc-slider.mat-mdc-slider-with-animation .mdc-slider__track--active_fill {
  transition-duration: 80ms;
}
.mat-mdc-slider.mdc-slider--discrete .mdc-slider__thumb,
.mat-mdc-slider.mdc-slider--discrete .mdc-slider__track--active_fill {
  transition-duration: 0ms;
}
.mat-mdc-slider.mat-mdc-slider-with-animation .mdc-slider__thumb,
.mat-mdc-slider.mat-mdc-slider-with-animation .mdc-slider__track--active_fill {
  transition-duration: 80ms;
}
.mat-mdc-slider .mat-ripple .mat-ripple-element {
  background-color: var(--%NS%mat-slider-ripple-color, var(--%NS%mat-sys-primary));
}
.mat-mdc-slider .mat-ripple .mat-mdc-slider-hover-ripple {
  background-color: var(--%NS%mat-slider-hover-state-layer-color, color-mix(in srgb, var(--%NS%mat-sys-primary) 5%, transparent));
}
.mat-mdc-slider .mat-ripple .mat-mdc-slider-focus-ripple,
.mat-mdc-slider .mat-ripple .mat-mdc-slider-active-ripple {
  background-color: var(--%NS%mat-slider-focus-state-layer-color, color-mix(in srgb, var(--%NS%mat-sys-primary) 20%, transparent));
}
.mat-mdc-slider._mat-animation-noopable.mdc-slider--discrete .mdc-slider__thumb, .mat-mdc-slider._mat-animation-noopable.mdc-slider--discrete .mdc-slider__track--active_fill,
.mat-mdc-slider._mat-animation-noopable .mdc-slider__value-indicator {
  transition: none;
}
.mat-mdc-slider .mat-focus-indicator::before {
  border-radius: 50%;
}

.mdc-slider__thumb--focused .mat-focus-indicator::before {
  content: "";
}
`],encapsulation:2})})()}return a})();var Ae={provide:de,useExisting:as(()=>dt),multi:!0};var dt=(()=>{class a{_ngZone=m(L$1);_elementRef=m(oe);_cdr=m(hC);_slider=m(lt);_platform=m(Se);_listenerCleanups;get value(){return Wb(this._hostElement.value,0)}set value(t){t===null&&(t=this._getDefaultValue()),t=isNaN(t)?0:t;let e=t+``;if(!this._hasSetInitialValue){this._initialValue=e;return}this._isActive||this._setValue(e)}_setValue(t){this._hostElement.value=t,this._updateThumbUIByValue(),this._slider._onValueChange(this),this._cdr.detectChanges(),this._slider._cdr.markForCheck()}valueChange=new ge;dragStart=new ge;dragEnd=new ge;get translateX(){return this._slider.min>=this._slider.max?(this._translateX=this._tickMarkOffset,this._translateX):(this._translateX===void 0&&(this._translateX=this._calcTranslateXByValue()),this._translateX)}set translateX(t){this._translateX=t}_translateX;thumbPosition=o.END;get min(){return Wb(this._hostElement.min,0)}set min(t){this._hostElement.min=t+``,this._cdr.detectChanges()}get max(){return Wb(this._hostElement.max,0)}set max(t){this._hostElement.max=t+``,this._cdr.detectChanges()}get step(){return Wb(this._hostElement.step,0)}set step(t){this._hostElement.step=t+``,this._cdr.detectChanges()}get disabled(){return Le$1(this._hostElement.disabled)}set disabled(t){this._hostElement.disabled=t,this._cdr.detectChanges(),this._slider.disabled!==this.disabled&&(this._slider.disabled=this.disabled)}get percentage(){return this._slider.min>=this._slider.max?this._slider._isRtl()?1:0:(this.value-this._slider.min)/(this._slider.max-this._slider.min)}get fillPercentage(){return this._slider._cachedWidth?this._translateX===0?0:this.translateX/this._slider._cachedWidth:this._slider._isRtl()?1:0}_hostElement=this._elementRef.nativeElement;_valuetext=Tt(``);_knobRadius=8;_tickMarkOffset=3;_isActive=!1;_isFocused=!1;_setIsFocused(t){this._isFocused=t}_hasSetInitialValue=!1;_initialValue;_formControl;_destroyed=new B;_skipUIUpdate=!1;_onChangeFn;_onTouchedFn=()=>{};_isControlInitialized=!1;constructor(){this._ngZone.runOutsideAngular(()=>{let t=m(jr),e=this._onPointerUp.bind(this);this._listenerCleanups=[t.listen(this._hostElement,`pointerdown`,this._onPointerDown.bind(this)),t.listen(this._hostElement,`pointermove`,this._onPointerMove.bind(this)),t.listen(this._hostElement,`pointerup`,e),t.listen(this._hostElement,`pointercancel`,e)]})}ngOnDestroy(){this._listenerCleanups.forEach(t=>t()),this._destroyed.next(),this._destroyed.complete(),this.dragStart.complete(),this.dragEnd.complete()}initProps(){this._updateWidthInactive(),this.disabled!==this._slider.disabled&&(this._slider.disabled=!0),this.step=this._slider.step,this.min=this._slider.min,this.max=this._slider.max,this._initValue()}initUI(){this._updateThumbUIByValue()}_initValue(){this._hasSetInitialValue=!0,this._initialValue===void 0?this.value=this._getDefaultValue():(this._hostElement.value=this._initialValue,this._updateThumbUIByValue(),this._slider._onValueChange(this),this._cdr.detectChanges())}_getDefaultValue(){return this.min}_onBlur(){this._setIsFocused(!1),this._onTouchedFn()}_onFocus(){this._slider._setTransition(!1),this._slider._updateTrackUI(this),this._setIsFocused(!0)}_onChange(){this.valueChange.emit(this.value),this._isActive&&this._updateThumbUIByValue({withAnimation:!0})}_onInput(){this._onChangeFn?.(this.value),(this._slider.step||!this._isActive)&&this._updateThumbUIByValue({withAnimation:!this._isActive}),this._slider._onValueChange(this)}_onNgControlValueChange(){(!this._isActive||!this._isFocused)&&(this._slider._onValueChange(this),this._updateThumbUIByValue()),this._slider.disabled=this._formControl.disabled}_onPointerDown(t){if(!(this.disabled||t.button!==0)){if(this._platform.IOS){let e=this._slider._isCursorOnSliderThumb(t,this._slider._getThumb(this.thumbPosition)._hostElement.getBoundingClientRect());this._isActive=e,this._updateWidthActive(),this._slider._updateDimensions();return}this._isActive=!0,this._setIsFocused(!0),this._updateWidthActive(),this._slider._updateDimensions(),this._slider.step||this._updateThumbUIByPointerEvent(t,{withAnimation:!0}),this.disabled||(this._handleValueCorrection(t),this.dragStart.emit({source:this,parent:this._slider,value:this.value}))}}_handleValueCorrection(t){this._skipUIUpdate=!0,setTimeout(()=>{this._skipUIUpdate=!1,this._fixValue(t)},0)}_fixValue(t){let e=t.clientX-this._slider._cachedLeft,i=this._slider._cachedWidth,r=this._slider.step===0?1:this._slider.step,m=Math.floor((this._slider.max-this._slider.min)/r),p=this._slider._isRtl()?1-e/i:e/i,v=Math.round(p*m)/m*(this._slider.max-this._slider.min)+this._slider.min,u=Math.round(v/r)*r;if(u===this.value){this._slider._onValueChange(this),this._slider.step>0?this._updateThumbUIByValue():this._updateThumbUIByPointerEvent(t,{withAnimation:this._slider._hasAnimation});return}this.value=u,this.valueChange.emit(this.value),this._onChangeFn?.(this.value),this._slider._onValueChange(this),this._slider.step>0?this._updateThumbUIByValue():this._updateThumbUIByPointerEvent(t,{withAnimation:this._slider._hasAnimation})}_onPointerMove(t){!this._slider.step&&this._isActive&&this._updateThumbUIByPointerEvent(t)}_onPointerUp(){this._isActive&&(this._isActive=!1,this._platform.SAFARI&&this._setIsFocused(!1),this.dragEnd.emit({source:this,parent:this._slider,value:this.value}),setTimeout(()=>this._updateWidthInactive(),this._platform.IOS?10:0))}_clamp(t){let e=this._tickMarkOffset,i=this._slider._cachedWidth-this._tickMarkOffset;return Math.max(Math.min(t,i),e)}_calcTranslateXByValue(){return this._slider._isRtl()?(1-this.percentage)*(this._slider._cachedWidth-this._tickMarkOffset*2)+this._tickMarkOffset:this.percentage*(this._slider._cachedWidth-this._tickMarkOffset*2)+this._tickMarkOffset}_calcTranslateXByPointerEvent(t){return t.clientX-this._slider._cachedLeft}_updateWidthActive(){}_updateWidthInactive(){this._hostElement.style.padding=`0 ${this._slider._inputPadding}px`,this._hostElement.style.width=`calc(100% + ${this._slider._inputPadding-this._tickMarkOffset*2}px)`,this._hostElement.style.left=`-${this._slider._rippleRadius-this._tickMarkOffset}px`}_updateThumbUIByValue(t){this.translateX=this._clamp(this._calcTranslateXByValue()),this._updateThumbUI(t)}_updateThumbUIByPointerEvent(t,e){this.translateX=this._clamp(this._calcTranslateXByPointerEvent(t)),this._updateThumbUI(e)}_updateThumbUI(t){this._slider._setTransition(!!t?.withAnimation),this._slider._onTranslateXChange(this)}writeValue(t){(this._isControlInitialized||t!==null)&&(this.value=t)}registerOnChange(t){this._onChangeFn=t,this._isControlInitialized=!0}registerOnTouched(t){this._onTouchedFn=t}setDisabledState(t){this.disabled=t}focus(){this._hostElement.focus()}blur(){this._hostElement.blur()}static ɵfac=function(e){return new(e||a)};static ɵdir=we$1({type:a,selectors:[[`input`,`matSliderThumb`,``]],hostAttrs:[`type`,`range`,1,`mdc-slider__input`],hostVars:1,hostBindings:function(e,i){e&1&&nb(`change`,function(){return i._onChange()})(`input`,function(){return i._onInput()})(`blur`,function(){return i._onBlur()})(`focus`,function(){return i._onFocus()}),e&2&&Xn(`aria-valuetext`,i._valuetext())},inputs:{value:[2,`value`,`value`,Wb]},outputs:{valueChange:`valueChange`,dragStart:`dragStart`,dragEnd:`dragEnd`},exportAs:[`matSliderThumb`],features:[Rb([Ae,{provide:Me,useExisting:a}])]})}return a})();var Ie=(()=>{class a{static ɵfac=function(e){return new(e||a)};static ɵmod=Fe$1({type:a});static ɵinj=Te({imports:[Ya]})}return a})();var De=[`video`];var Oe=()=>({tab:`camera`});var Ue=()=>({tab:`where`});var Be=(a,n)=>n.key;var Le=(a,n)=>n.id;var ze=(a,n)=>n.name;function We(a,n){a&1&&(ta(0,`a`,4),Xg(1,`mat-icon`,12),fd()),a&2&&Qg(`queryParams`,OS(1,Oe))}function Fe(a,n){if(a&1){let t=Uw();ta(0,`button`,13),nb(`click`,function(){let i=xp(t).$implicit,r=$w();return Np(r.openRegion(i))}),ta(1,`span`,14),vS(2),fd()()}if(a&2){let t=n.$implicit,e=$w();cS(e.boxStyle(t)),Xn(`aria-label`,`Analyze `+t.label),qn(2),_b(``,t.label,` `,(t.score*100).toFixed(0),`%`)}}function Xe(a,n){if(a&1){let t=Uw();ta(0,`div`,9),Xg(1,`mat-icon`,15),ta(2,`button`,16),nb(`click`,function(){xp(t);let i=$w();return Np(i.start())}),vS(3),fd(),ta(4,`span`,17),vS(5),ta(6,`a`,18),vS(7,`Change`),fd()()()}if(a&2){let t=$w();qn(2),Qg(`disabled`,t.starting()),qn(),Db(t.starting()?`Opening camera…`:`Start camera`),qn(2),hd(``,t.privacyNote(),` `),qn(),Qg(`queryParams`,OS(4,Ue))}}function He(a,n){if(a&1&&(ta(0,`span`,17),vS(1),fd()),a&2){let t=$w(2);qn(),Ib(``,t.lastMs(),` ms · `,t.fps().toFixed(1),` fps`,t.source()?` · `+t.source():``)}}function $e(a,n){if(a&1){let t=Uw();ta(0,`div`,10)(1,`button`,19),nb(`click`,function(){xp(t);let i=$w();return Np(i.stop())}),Xg(2,`mat-icon`,20),vS(3,` Stop`),fd(),ta(4,`button`,19),nb(`click`,function(){xp(t);let i=$w();return Np(i.flip())}),Xg(5,`mat-icon`,21),vS(6,` Flip`),fd(),ta(7,`mat-slide-toggle`,22),nb(`change`,function(){xp(t);let i=$w();return Np(i.toggleLive())}),vS(8,`Live detection`),fd(),ta(9,`button`,23),nb(`click`,function(){xp(t);let i=$w();return Np(i.openRegion(null))}),Xg(10,`mat-icon`,24),vS(11,` Analyze frame`),fd(),ta(12,`div`,25)(13,`span`,17),vS(14,`Min confidence`),fd(),ta(15,`mat-slider`,26)(16,`input`,27),nb(`valueChange`,function(i){xp(t);let r=$w();return Np(r.setThreshold(i))}),fd()()(),Jn(17,He,2,3,`span`,17),fd()}if(a&2){let t=$w();qn(7),Qg(`checked`,t.live()),qn(8),Qg(`displayWith`,t.pct),qn(),Qg(`value`,t.threshold()),qn(),er(t.lastMs()?17:-1)}}function je(a,n){if(a&1&&(ta(0,`div`,11),Xg(1,`mat-icon`,28),vS(2),fd()),a&2){let t=$w();qn(2),hd(` `,t.error())}}function Qe(a,n){if(a&1&&(ta(0,`mat-button-toggle`,36),Xg(1,`mat-icon`,40),vS(2),fd()),a&2){let t=n.$implicit;Qg(`value`,t.id)(`matTooltip`,t.hint),qn(),Qg(`svgIcon`,t.icon),qn(),hd(` `,t.label)}}function qe(a,n){if(a&1&&(ta(0,`mat-option`,45),vS(1),fd()),a&2){let t=n.$implicit,e=$w(3);Qg(`value`,t.name),qn(),Db(e.modelLabel(t))}}function Ge(a,n){if(a&1){let t=Uw();ta(0,`mat-form-field`,41)(1,`mat-label`),vS(2,`Question (optional)`),fd(),ta(3,`input`,42),EI(),Tb(`ngModelChange`,function(i){xp(t);let r=$w(2);return CS(r.prompt,i)||(r.prompt=i),Np(i)}),nb(`keydown.enter`,function(){xp(t);let i=$w(2);return Np(i.analyze())}),fd()(),ta(4,`mat-form-field`,41)(5,`mat-label`),vS(6,`Model`),fd(),ta(7,`mat-select`,43),nb(`selectionChange`,function(i){xp(t);let r=$w(2);return Np(r.setModel(i.value))}),ta(8,`mat-option`,44),vS(9,`Automatic`),fd(),Fw(10,qe,2,2,`mat-option`,45,ze),fd()()}if(a&2){let t=$w(2);qn(3),Cb(`ngModel`,t.prompt),_I(),qn(4),Qg(`value`,t.model),qn(3),Pw(t.visionModels())}}function Ze(a,n){a&1&&Xg(0,`mat-progress-bar`,37)}function Ye(a,n){if(a&1&&(ta(0,`p`,38),vS(1),fd()),a&2){let t=$w(2);qn(),Db(t.sheetError())}}function Ke(a,n){if(a&1&&(ta(0,`div`,52),vS(1),fd(),Xg(2,`div`,53),LS(3,`md`)),a&2){let t=$w();qn(),hd(`AI`,t.model?` · `+t.model:``),qn(),Qg(`innerHTML`,BS(3,2,t.answer),JD)}}function Je(a,n){if(a&1&&(ta(0,`div`,52),vS(1,`Text (OCR)`),fd(),ta(2,`pre`,54),vS(3),fd()),a&2){let t=$w();qn(3),Db(t.ocr.text||`No text found.`)}}function ti(a,n){if(a&1){let t=Uw();ta(0,`div`,39),Jn(1,Ke,4,4),Jn(2,Je,4,1),ta(3,`div`,46)(4,`button`,47),nb(`click`,function(){xp(t);let i=$w(2);return Np(i.copyResult())}),Xg(5,`mat-icon`,48),vS(6,` Copy`),fd(),ta(7,`button`,47),nb(`click`,function(){xp(t);let i=$w(2);return Np(i.speak())}),Xg(8,`mat-icon`,49),vS(9,` Read aloud`),fd(),Xg(10,`span`,50),ta(11,`span`,51),vS(12),fd()()()}if(a&2){let t=n;qn(),er(t.answer?1:-1),qn(),er(t.ocr?2:-1),qn(10),_b(``,t.elapsed_ms,` ms · `,t.source)}}function ei(a,n){if(a&1){let t=Uw();ta(0,`div`,29),nb(`click`,function(){xp(t);let i=$w();return Np(i.closeSheet())}),fd(),ta(1,`aside`,30)(2,`div`,31)(3,`h3`),vS(4),fd(),ta(5,`button`,32),nb(`click`,function(){xp(t);let i=$w();return Np(i.closeSheet())}),Xg(6,`mat-icon`,33),fd()(),Xg(7,`img`,34),ta(8,`mat-button-toggle-group`,35),nb(`change`,function(i){xp(t);let r=$w();return Np(r.setMode(i.value))}),Fw(9,Qe,3,4,`mat-button-toggle`,36,Le),fd(),Jn(11,Ge,12,2),ta(12,`button`,16),nb(`click`,function(){xp(t);let i=$w();return Np(i.analyze())}),vS(13),fd(),Jn(14,Ze,1,0,`mat-progress-bar`,37),Jn(15,Ye,2,1,`p`,38),Jn(16,ti,13,4,`div`,39),fd()}if(a&2){let t,e=$w();qn(4),Db(e.label()?`Analyze: `+e.label():`Analyze frame`),qn(3),Qg(`src`,e.crop()),qn(),Qg(`value`,e.mode),qn(),Pw(e.modes),qn(2),er(e.needsLlm()?11:-1),qn(),Qg(`disabled`,e.busy()),qn(),Db(e.busy()?`Working…`:`Run`),qn(),er(e.busy()?14:-1),qn(),er(e.sheetError()?15:-1),qn(),er((t=e.result())?16:-1,t)}}var ii=[{id:`ocr_llm`,label:`Read + ask AI`,hint:`OCR, then a vision model gets the image and the text`,icon:`document_scanner`},{id:`ocr`,label:`Read text`,hint:`OCR only`,icon:`text_fields`},{id:`llm`,label:`Ask AI`,hint:`A vision model looks at the image`,icon:`visibility`},{id:`ocr_text_llm`,label:`Read, ask AI (text)`,hint:`OCR, then any chat model gets only the text`,icon:`notes`}];var ni=716800;var ct=a=>new Promise(n=>setTimeout(n,a));var Re=class a{notify=m(De$1);mobile=l8;modes=ii;video=M2(`video`);status=Tt(null);statusError=Tt(``);models=Tt([]);running=Tt(!1);starting=Tt(!1);live=Tt(!0);threshold=Tt(this.loadThreshold());detections=Tt([]);lastMs=Tt(0);fps=Tt(0);source=Tt(``);error=Tt(``);videoW=Tt(16);videoH=Tt(9);facing=`environment`;stream=null;gen=0;sheetOpen=Tt(!1);crop=Tt(``);label=Tt(``);b64=``;mode=localStorage.getItem(`mtrxai_camera_mode`)||`ocr_llm`;model=localStorage.getItem(`mtrxai_camera_model`)||``;prompt=``;busy=Tt(!1);result=Tt(null);sheetError=Tt(``);engineSummary=GS(()=>{let n=this.status();if(!n)return{text:this.statusError()||`Checking engines…`,tone:`neutral`};if(n.endpoint)return{text:`External vision endpoint`,tone:`info`};if(n.local_available){let i=n.engine?.detect?.downloaded&&n.engine?.ocr?.downloaded;return{text:i?`Engines ready on this peer`:`Engines download on first use`,tone:i?`good`:`info`}}let t=n.paired_remotes?.[0];if(t&&n.use_paired_remotes)return{text:`Runs on `+t.name+` (paired)`,tone:`info`};let e=n.where?.networks.length??0;return e?{text:`Runs on peers of `+(e===1?`a private network`:e+` private networks`),tone:`info`}:{text:this.mobile?`Pair a desktop to run vision`:`Vision engines not available here`,tone:`warn`}});privacyNote=GS(()=>{let n=this.status()?.where,t=[n?.private_peers?`peers in the private networks you ticked`:``,n?.cloud?`cloud services`:``].filter(Boolean).join(` and `);return`Frames are processed in memory and never stored by mtrxAI. `+(t?`You allowed `+t+` to receive them.`:`They only go to your own devices.`)});frameRatio=GS(()=>this.videoW()/this.videoH());needsLlm=()=>this.mode!==`ocr`;visionModels=GS(()=>this.models());onVisibility=()=>{document.hidden&&this.running()&&this.stop()};async ngOnInit(){document.addEventListener(`visibilitychange`,this.onVisibility),await this.refreshStatus()}ngOnDestroy(){document.removeEventListener(`visibilitychange`,this.onVisibility),this.stop()}loadThreshold(){let n=parseFloat(localStorage.getItem(`mtrxai_camera_threshold`)||``);return n>=.05&&n<=.99?n:.5}async refreshStatus(){try{this.status.set(await vi(`GET`,`/api/client/vision/status`)),this.statusError.set(``)}catch(t){this.statusError.set(XG(t))}let n=[];try{let t=this.status();t&&!t.local_available&&t.use_paired_remotes&&t.paired_remotes?.length?n=(await vi(`POST`,`/api/client/agent/remotes/`+QG(t.paired_remotes[0].remote_id)+`/call`,{method:`GET`,path:`/api/client/chat/models?data=camera`,body:null}))?.models??[]:n=(await vi(`GET`,`/api/client/chat/models?data=camera`)).models??[]}catch{}this.models.set(n)}async start(){if(!(this.running()||this.starting())){if(this.error.set(``),!navigator.mediaDevices?.getUserMedia){this.error.set(`Camera not available in this browser (it needs HTTPS or the mtrxAI app).`);return}this.starting.set(!0);try{this.stream=await navigator.mediaDevices.getUserMedia({video:{facingMode:this.facing,width:{ideal:1280},height:{ideal:720}},audio:!1});let n=this.video().nativeElement;n.srcObject=this.stream,await n.play().catch(()=>{}),await new Promise(t=>{if(n.videoWidth)return t();n.onloadedmetadata=()=>t(),setTimeout(t,2e3)}),this.videoW.set(n.videoWidth||16),this.videoH.set(n.videoHeight||9),this.running.set(!0),this.detections.set([]),this.loop(++this.gen)}catch(n){this.error.set(`Cannot open the camera: `+XG(n)),this.stop()}finally{this.starting.set(!1)}}}stop(){this.gen++,this.running.set(!1),this.stream?.getTracks().forEach(t=>t.stop()),this.stream=null;let n=this.video()?.nativeElement;n&&(n.srcObject=null),this.detections.set([])}async flip(){this.facing=this.facing===`environment`?`user`:`environment`,this.running()&&(this.stop(),await this.start())}toggleLive(){this.live.update(n=>!n),this.live()||this.detections.set([])}setThreshold(n){this.threshold.set(Math.min(.95,Math.max(.1,n||.5))),localStorage.setItem(`mtrxai_camera_threshold`,String(this.threshold()))}grab(n,t,e){let i=this.video()?.nativeElement;if(!i)return null;let r=i.videoWidth,m=i.videoHeight;if(!r||!m)return null;let[p,h,v,u]=n||[0,0,1,1],C=Math.max(0,p*r),I=Math.max(0,h*m),H=Math.min(r-C,v*r),$=Math.min(m-I,u*m);if(H<8||$<8)return null;let mt=Math.min(1,t/Math.max(H,$)),D=document.createElement(`canvas`);D.width=Math.max(8,Math.round(H*mt)),D.height=Math.max(8,Math.round($*mt)),D.getContext(`2d`).drawImage(i,C,I,H,$,0,0,D.width,D.height);let tt=D.toDataURL(`image/jpeg`,e);return{url:tt,b64:tt.slice(tt.indexOf(`,`)+1)}}async loop(n){let t=0;for(;n===this.gen&&this.running();){if(!this.live()||this.sheetOpen()||document.hidden){await ct(250);continue}let e=this.grab(null,640,.7);if(!e){await ct(200);continue}let i=performance.now();try{let r=await vi(`POST`,`/api/client/vision/detect`,{image_b64:e.b64,mime:`image/jpeg`,score_threshold:this.threshold(),max_detections:30});if(n!==this.gen)break;this.detections.set((r.detections??[]).map((p,h)=>te(A({},p),{key:h+`:`+p.label}))),this.source.set(r.source||``);let m=Math.round(performance.now()-i);this.lastMs.set(m),this.fps.set(m?Math.min(30,1e3/(m+120)):0),this.error.set(``),t=0}catch(r){if(n!==this.gen)break;this.error.set(XG(r)),t=Math.min(5e3,t?t*2:1e3)}await ct(120+t)}}boxStyle(n){let[t,e,i,r]=n.box;return{left:t*100+`%`,top:e*100+`%`,width:i*100+`%`,height:r*100+`%`}}openRegion(n){let t=[0,0,1,1];if(n){let[i,r,m,p]=n.box,h=m*.08,v=p*.08;t=[Math.max(0,i-h),Math.max(0,r-v),Math.min(1,m+2*h),Math.min(1,p+2*v)]}let e=null;for(let[i,r]of[[1280,.85],[1024,.8],[800,.75],[640,.7]])if(e=this.grab(t,i,r),!e||e.b64.length<=ni)break;if(!e){this.error.set(`No camera frame yet.`);return}this.label.set(n?.label??``),this.crop.set(e.url),this.b64=e.b64,this.result.set(null),this.sheetError.set(``),this.prompt=``,this.sheetOpen.set(!0)}closeSheet(){this.sheetOpen.set(!1),this.busy.set(!1),this.b64=``}setMode(n){this.mode=n,localStorage.setItem(`mtrxai_camera_mode`,n)}setModel(n){this.model=n,localStorage.setItem(`mtrxai_camera_model`,n)}async analyze(){if(!(this.busy()||!this.b64)){this.busy.set(!0),this.sheetError.set(``),this.result.set(null);try{let n={image_b64:this.b64,mime:`image/jpeg`,mode:this.mode};this.label()&&(n.label=this.label()),this.prompt.trim()&&(n.prompt=this.prompt.trim()),this.model&&this.needsLlm()&&(n.model=this.model),this.result.set(await vi(`POST`,`/api/client/vision/analyze`,n))}catch(n){this.sheetError.set(XG(n))}finally{this.busy.set(!1)}}}copyResult(){let n=this.result();this.notify.copy([n?.answer,n?.ocr?.text].filter(Boolean).join(`

`),`Copied`)}async speak(){let n=this.result(),t=(n?.answer?Ao(n.answer):n?.ocr?.text||``).trim().slice(0,1500);if(t)try{let e=await vi(`POST`,`/api/client/speech/synthesize`,{text:t});new Audio(`data:`+(e.mime||`audio/mpeg`)+`;base64,`+e.audio_b64).play().catch(()=>{})}catch{if(window.speechSynthesis){let e=new SpeechSynthesisUtterance(t);e.lang=navigator.language||`en-US`,window.speechSynthesis.speak(e)}}}pct=n=>Math.round(n*100)+`%`;modelLabel(n){return n.name+(n.vision?` (vision)`:``)+(n.location===`remote`?` · remote`:``)}static ɵfac=function(t){return new(t||a)};static ɵcmp=_e({type:a,selectors:[[`app-camera`]],viewQuery:function(t,e){t&1&&cb(e.video,De,5),t&2&&Zw()},decls:15,vars:11,consts:[[`video`,``],[1,`page`],[`heading`,`Camera`,`icon`,`photo_camera`,`description`,`Point at something: detected objects get a box. Tap one to read its text or ask AI about it.`],[3,`tone`],[`mat-icon-button`,``,`routerLink`,`/settings`,`matTooltip`,`Camera engine settings`,3,`queryParams`],[1,`stage`],[1,`frame`],[`playsinline`,``,`muted`,``,`autoplay`,``],[1,`box`,3,`style`],[1,`idle`],[1,`controls`],[1,`err`],[`svgIcon`,`settings`],[1,`box`,3,`click`],[1,`tag`],[`svgIcon`,`photo_camera`],[`mat-flat-button`,``,3,`click`,`disabled`],[1,`small`,`muted`],[`routerLink`,`/settings`,1,`link`,3,`queryParams`],[`mat-stroked-button`,``,3,`click`],[`svgIcon`,`stop`],[`svgIcon`,`flip_camera_android`],[3,`change`,`checked`],[`mat-flat-button`,``,3,`click`],[`svgIcon`,`center_focus_strong`],[1,`thr`],[`min`,`0.1`,`max`,`0.95`,`step`,`0.05`,`discrete`,``,3,`displayWith`],[`matSliderThumb`,``,3,`valueChange`,`value`],[`svgIcon`,`error`],[1,`scrim`,3,`click`],[`role`,`dialog`,`aria-label`,`Analyze`,1,`sheet`],[1,`row`,`between`],[`mat-icon-button`,``,`aria-label`,`Close`,3,`click`],[`svgIcon`,`close`],[`alt`,`Selected region`,1,`crop`,3,`src`],[`hideSingleSelectionIndicator`,``,1,`modes`,3,`change`,`value`],[3,`value`,`matTooltip`],[`mode`,`indeterminate`],[1,`error-text`],[1,`result`],[3,`svgIcon`],[1,`full`],[`matInput`,``,`placeholder`,`e.g. What is the expiry date?`,3,`ngModelChange`,`keydown.enter`,`ngModel`],[3,`selectionChange`,`value`],[`value`,``],[3,`value`],[1,`row`,`wrap`],[`mat-button`,``,3,`click`],[`svgIcon`,`content_copy`],[`svgIcon`,`volume_up`],[1,`spacer`],[1,`small`,`subtle`],[1,`label`],[1,`ans`,`md`,3,`innerHTML`],[1,`code`]],template:function(t,e){t&1&&(ta(0,`div`,1)(1,`app-page-header`,2)(2,`app-pill`,3),vS(3),fd(),Jn(4,We,2,2,`a`,4),fd(),ta(5,`div`,5)(6,`div`,6),Xg(7,`video`,7,0),Fw(9,Fe,3,5,`button`,8,Be),Jn(11,Xe,8,5,`div`,9),fd(),Jn(12,$e,18,4,`div`,10),Jn(13,je,3,1,`div`,11),fd()(),Jn(14,ei,17,9)),t&2&&(qn(2),Qg(`tone`,e.engineSummary().tone),qn(),Db(e.engineSummary().text),qn(),er(e.mobile?-1:4),qn(2),pb(`aspect-ratio`,e.videoW()+` / `+e.videoH())(`width`,`min(100%, calc(66vh * `+e.frameRatio().toFixed(4)+`))`),qn(3),Pw(e.detections()),qn(2),er(e.running()?-1:11),qn(),er(e.running()?12:-1),qn(),er(e.error()?13:-1),qn(),er(e.sheetOpen()?14:-1))},dependencies:[In,Ge$1,bn,Kt,Ut,DG,JT,tx,$G,fx,Ie,we,dt,ke,ie,C,zn,ze$1,tt,et,_n,gt,L$2,At,dt$1,et$1,j,L$3,Vt,ct$1,M,_,Pr],styles:[`.stage[_ngcontent-%COMP%]{display:flex;flex-direction:column;align-items:center;gap:12px}.frame[_ngcontent-%COMP%]{position:relative;background:#000;border-radius:14px;overflow:hidden;border:1px solid var(--%NS%app-border);max-width:100%;min-height:220px}video[_ngcontent-%COMP%]{position:absolute;inset:0;width:100%;height:100%;object-fit:fill}.box[_ngcontent-%COMP%]{position:absolute;border:2px solid #34d399;border-radius:6px;background:#34d39914;cursor:pointer;padding:0}.box[_ngcontent-%COMP%]:hover, .box[_ngcontent-%COMP%]:focus-visible{background:#34d39933;outline:none}.tag[_ngcontent-%COMP%]{position:absolute;left:-2px;top:-22px;background:#34d399;color:#052e16;font:var(--%NS%mat-sys-label-small);font-weight:600;padding:2px 6px;border-radius:4px;white-space:nowrap}.idle[_ngcontent-%COMP%]{position:absolute;inset:0;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:12px;padding:24px;text-align:center;background:radial-gradient(circle at 50% 40%,#1c1c1c,#050505)}.idle[_ngcontent-%COMP%]   mat-icon[_ngcontent-%COMP%]{width:48px;height:48px;color:var(--%NS%app-subtle)}.idle[_ngcontent-%COMP%]   .small[_ngcontent-%COMP%]{max-width:420px}.controls[_ngcontent-%COMP%]{display:flex;flex-wrap:wrap;gap:10px;align-items:center;justify-content:center}.thr[_ngcontent-%COMP%]{display:flex;align-items:center;gap:6px}.err[_ngcontent-%COMP%]{display:flex;gap:8px;align-items:center;color:var(--%NS%app-bad)}.scrim[_ngcontent-%COMP%]{position:fixed;inset:0;background:#00000080;z-index:50}.sheet[_ngcontent-%COMP%]{position:fixed;z-index:51;right:0;top:0;bottom:0;width:min(440px,100vw);background:var(--%NS%app-card);border-left:1px solid var(--%NS%app-border);padding:16px;display:flex;flex-direction:column;gap:12px;overflow-y:auto;box-sizing:border-box}.sheet[_ngcontent-%COMP%]   h3[_ngcontent-%COMP%]{margin:0;font:var(--%NS%mat-sys-title-medium)}.crop[_ngcontent-%COMP%]{max-width:100%;max-height:240px;object-fit:contain;border-radius:10px;align-self:center;background:#000}.modes[_ngcontent-%COMP%]{flex-wrap:wrap}.modes[_ngcontent-%COMP%]   mat-icon[_ngcontent-%COMP%]{width:18px;height:18px;vertical-align:-4px}.result[_ngcontent-%COMP%]{display:flex;flex-direction:column;gap:6px;border-top:1px solid var(--%NS%app-border);padding-top:10px}.ans[_ngcontent-%COMP%]{margin:0}@media(max-width:600px){.sheet[_ngcontent-%COMP%]{top:auto;height:85dvh;border-left:0;border-top:1px solid var(--%NS%app-border);border-radius:16px 16px 0 0}}`]})};export{Re as CameraPage};