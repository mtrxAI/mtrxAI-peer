import{$n as Qr,$r as ih,Bi as we$1,Cr as Xn,Di as t4,Dr as Yw,Ei as sx,En as Kn,Er as Ye,Fi as uc,Fr as _e$1,Gr as fo,Gt as $r,Hr as eb,Ir as an$1,Jn as Pe,Jt as B,Kr as g,Mn as Le,Mr as Zw,Nn as Lr,Oi as ta,On as Ky,Qr as ib,Si as ro,Tr as Ya,Ur as er,Wi as zb,Wn as Nv,Wr as fd,Xt as Bu,Yn as Pt,_r as Vv,_t as V,ai as m,an as Ev,bi as qn,bn as Jn,cn as Fe,di as oa,dr as Tt,fi as oe$1,fr as Ue,gi as pn,gn as Hv,gr as Vp,in as Ei,jr as Ze$1,k as g$1,li as nb,mr as Va,nr as Rb,or as Se,pi as ov,qr as ge$2,ri as k,rn as Ea,rr as Rt,si as me$1,tn as Dv,ur as Te,wn as Ke,wr as Xz,xn as K,yt as ge$1,zr as bC}from"./main-DMI4YVHL.js";var R=new g(`CDK_TABLE`);var re=(()=>{class n{template=m(Lr);static ɵfac=function(t){return new(t||n)};static ɵdir=we$1({type:n,selectors:[[``,`cdkCellDef`,``]]})}return n})();var ae=(()=>{class n{template=m(Lr);static ɵfac=function(t){return new(t||n)};static ɵdir=we$1({type:n,selectors:[[``,`cdkHeaderCellDef`,``]]})}return n})();var ot=(()=>{class n{template=m(Lr);static ɵfac=function(t){return new(t||n)};static ɵdir=we$1({type:n,selectors:[[``,`cdkFooterCellDef`,``]]})}return n})();var A=(()=>{class n{_table=m(R,{optional:!0});_hasStickyChanged=!1;get name(){return this._name}set name(e){this._setNameInput(e)}_name;get sticky(){return this._sticky}set sticky(e){e!==this._sticky&&(this._sticky=e,this._hasStickyChanged=!0)}_sticky=!1;get stickyEnd(){return this._stickyEnd}set stickyEnd(e){e!==this._stickyEnd&&(this._stickyEnd=e,this._hasStickyChanged=!0)}_stickyEnd=!1;cell;headerCell;footerCell;cssClassFriendlyName;_columnCssClassName;hasStickyChanged(){let e=this._hasStickyChanged;return this.resetStickyChanged(),e}resetStickyChanged(){this._hasStickyChanged=!1}_updateColumnCssClassName(){this._columnCssClassName=[`cdk-column-${this.cssClassFriendlyName}`]}_setNameInput(e){e&&(this._name=e,this.cssClassFriendlyName=e.replace(/[^a-z0-9_-]/gi,`-`),this._updateColumnCssClassName())}static ɵfac=function(t){return new(t||n)};static ɵdir=we$1({type:n,selectors:[[``,`cdkColumnDef`,``]],contentQueries:function(t,o,r){if(t&1&&ib(r,re,5)(r,ae,5)(r,ot,5),t&2){let a;Zw(a=Yw())&&(o.cell=a.first),Zw(a=Yw())&&(o.headerCell=a.first),Zw(a=Yw())&&(o.footerCell=a.first)}},inputs:{name:[0,`cdkColumnDef`,`name`],sticky:[2,`sticky`,`sticky`,Le],stickyEnd:[2,`stickyEnd`,`stickyEnd`,Le]}})}return n})();var oe=class{constructor(l,e){e.nativeElement.classList.add(...l._columnCssClassName)}};var rt=(()=>{class n extends oe{constructor(){super(m(A),m(oe$1))}static ɵfac=function(t){return new(t||n)};static ɵdir=we$1({type:n,selectors:[[`cdk-header-cell`],[`th`,`cdk-header-cell`,``]],hostAttrs:[`role`,`columnheader`,1,`cdk-header-cell`],features:[an$1]})}return n})();var at=(()=>{class n extends oe{constructor(){let e=m(A),t=m(oe$1);super(e,t);let o=e._table?._getCellRole();o&&t.nativeElement.setAttribute(`role`,o)}static ɵfac=function(t){return new(t||n)};static ɵdir=we$1({type:n,selectors:[[`cdk-cell`],[`td`,`cdk-cell`,``]],hostAttrs:[1,`cdk-cell`],features:[an$1]})}return n})();var me=(()=>{class n{template=m(Lr);_differs=m(zb);columns;_columnsDiffer;ngOnChanges(e){if(!this._columnsDiffer){let t=e.columns&&e.columns.currentValue||[];this._columnsDiffer=this._differs.find(t).create(),this._columnsDiffer.diff(t)}}getColumnsDiff(){return this._columnsDiffer.diff(this.columns)}extractCellTemplate(e){return this instanceof Y?e.headerCell.template:this instanceof fe?e.footerCell.template:e.cell.template}static ɵfac=function(t){return new(t||n)};static ɵdir=we$1({type:n,features:[oa]})}return n})();var Y=(()=>{class n extends me{_table=m(R,{optional:!0});_hasStickyChanged=!1;get sticky(){return this._sticky}set sticky(e){e!==this._sticky&&(this._sticky=e,this._hasStickyChanged=!0)}_sticky=!1;ngOnChanges(e){super.ngOnChanges(e)}hasStickyChanged(){let e=this._hasStickyChanged;return this.resetStickyChanged(),e}resetStickyChanged(){this._hasStickyChanged=!1}static ɵfac=(()=>{let e;return function(o){return(e||(e=ih(n)))(o||n)}})();static ɵdir=we$1({type:n,selectors:[[``,`cdkHeaderRowDef`,``]],inputs:{columns:[0,`cdkHeaderRowDef`,`columns`],sticky:[2,`cdkHeaderRowDefSticky`,`sticky`,Le]},features:[an$1,oa]})}return n})();var fe=(()=>{class n extends me{_table=m(R,{optional:!0});_hasStickyChanged=!1;get sticky(){return this._sticky}set sticky(e){e!==this._sticky&&(this._sticky=e,this._hasStickyChanged=!0)}_sticky=!1;ngOnChanges(e){super.ngOnChanges(e)}hasStickyChanged(){let e=this._hasStickyChanged;return this.resetStickyChanged(),e}resetStickyChanged(){this._hasStickyChanged=!1}static ɵfac=(()=>{let e;return function(o){return(e||(e=ih(n)))(o||n)}})();static ɵdir=we$1({type:n,selectors:[[``,`cdkFooterRowDef`,``]],inputs:{columns:[0,`cdkFooterRowDef`,`columns`],sticky:[2,`cdkFooterRowDefSticky`,`sticky`,Le]},features:[an$1,oa]})}return n})();var ie=(()=>{class n extends me{_table=m(R,{optional:!0});when;static ɵfac=(()=>{let e;return function(o){return(e||(e=ih(n)))(o||n)}})();static ɵdir=we$1({type:n,selectors:[[``,`cdkRowDef`,``]],inputs:{columns:[0,`cdkRowDefColumns`,`columns`],when:[0,`cdkRowDefWhen`,`when`]},features:[an$1]})}return n})();var z=(()=>{class n{_viewContainer=m($r);cells;context;static mostRecentCellOutlet=null;constructor(){n.mostRecentCellOutlet=this}ngOnDestroy(){n.mostRecentCellOutlet===this&&(n.mostRecentCellOutlet=null)}static ɵfac=function(t){return new(t||n)};static ɵdir=we$1({type:n,selectors:[[``,`cdkCellOutlet`,``]]})}return n})();var pe=(()=>{class n{static ɵfac=function(t){return new(t||n)};static ɵcmp=_e$1({type:n,selectors:[[`cdk-header-row`],[`tr`,`cdk-header-row`,``]],hostAttrs:[`role`,`row`,1,`cdk-header-row`],decls:1,vars:0,consts:[[`cdkCellOutlet`,``]],template:function(t,o){t&1&&eb(0,0)},dependencies:[z],encapsulation:2,changeDetection:1})}return n})();var ge=(()=>{class n{static ɵfac=function(t){return new(t||n)};static ɵcmp=_e$1({type:n,selectors:[[`cdk-row`],[`tr`,`cdk-row`,``]],hostAttrs:[`role`,`row`,1,`cdk-row`],decls:1,vars:0,consts:[[`cdkCellOutlet`,``]],template:function(t,o){t&1&&eb(0,0)},dependencies:[z],encapsulation:2,changeDetection:1})}return n})();var se=(()=>{class n{templateRef=m(Lr);_contentClassNames=[`cdk-no-data-row`,`cdk-row`];_cellClassNames=[`cdk-cell`,`cdk-no-data-cell`];_cellSelector=`td, cdk-cell, [cdk-cell], .cdk-cell`;static ɵfac=function(t){return new(t||n)};static ɵdir=we$1({type:n,selectors:[[`ng-template`,`cdkNoDataRow`,``]]})}return n})();var Ze=[`top`,`bottom`,`left`,`right`];var he=class{_isNativeHtmlTable;_stickCellCss;_isBrowser;_needsPositionStickyOnElement;direction;_positionListener;_tableInjector;_elemSizeCache=/* @__PURE__ */ new WeakMap;_resizeObserver=globalThis?.ResizeObserver?new globalThis.ResizeObserver(l=>this._updateCachedSizes(l)):null;_updatedStickyColumnsParamsToReplay=[];_stickyColumnsReplayTimeout=null;_cachedCellWidths=[];_borderCellCss;_destroyed=!1;constructor(l,e,t=!0,o=!0,r,a,s){this._isNativeHtmlTable=l,this._stickCellCss=e,this._isBrowser=t,this._needsPositionStickyOnElement=o,this.direction=r,this._positionListener=a,this._tableInjector=s,this._borderCellCss={top:`${e}-border-elem-top`,bottom:`${e}-border-elem-bottom`,left:`${e}-border-elem-left`,right:`${e}-border-elem-right`}}clearStickyPositioning(l,e){(e.includes(`left`)||e.includes(`right`))&&this._removeFromStickyColumnReplayQueue(l);let t=[];for(let o of l)o.nodeType===o.ELEMENT_NODE&&t.push(o,...Array.from(o.children));Bu({write:()=>{for(let o of t)this._removeStickyStyle(o,e)}},{injector:this._tableInjector})}updateStickyColumns(l,e,t,o=!0,r=!0){if(!l.length||!this._isBrowser||!(e.some(b=>b)||t.some(b=>b))){this._positionListener?.stickyColumnsUpdated({sizes:[]}),this._positionListener?.stickyEndColumnsUpdated({sizes:[]});return}let a=l[0],s=a.children.length,i=this.direction===`rtl`,c=i?`right`:`left`,u=i?`left`:`right`,m=e.lastIndexOf(!0),p=t.indexOf(!0),g,be,ve;r&&this._updateStickyColumnReplayQueue({rows:[...l],stickyStartStates:[...e],stickyEndStates:[...t]}),Bu({earlyRead:()=>{g=this._getCellWidths(a,o),be=this._getStickyStartColumnPositions(g,e),ve=this._getStickyEndColumnPositions(g,t)},write:()=>{for(let b of l)for(let C=0;C<s;C++){let Re=b.children[C];e[C]&&this._addStickyStyle(Re,c,be[C],C===m),t[C]&&this._addStickyStyle(Re,u,ve[C],C===p)}this._positionListener&&g.some(b=>!!b)&&(this._positionListener.stickyColumnsUpdated({sizes:m===-1?[]:g.slice(0,m+1).map((b,C)=>e[C]?b:null)}),this._positionListener.stickyEndColumnsUpdated({sizes:p===-1?[]:g.slice(p).map((b,C)=>t[C+p]?b:null).reverse()}))}},{injector:this._tableInjector})}stickRows(l,e,t){if(!this._isBrowser)return;let o=t===`bottom`?l.slice().reverse():l,r=t===`bottom`?e.slice().reverse():e,a=[],s=[],i=[];Bu({earlyRead:()=>{for(let c=0,u=0;c<o.length;c++){if(!r[c])continue;a[c]=u;let m=o[c];i[c]=this._isNativeHtmlTable?Array.from(m.children):[m];let p=this._retrieveElementSize(m).height;u+=p,s[c]=p}},write:()=>{let c=r.lastIndexOf(!0);for(let u=0;u<o.length;u++){if(!r[u])continue;let m=a[u],p=u===c;for(let g of i[u])this._addStickyStyle(g,t,m,p)}t===`top`?this._positionListener?.stickyHeaderRowsUpdated({sizes:s,offsets:a,elements:i}):this._positionListener?.stickyFooterRowsUpdated({sizes:s,offsets:a,elements:i})}},{injector:this._tableInjector})}updateStickyFooterContainer(l,e){this._isNativeHtmlTable&&Bu({write:()=>{let t=l.querySelector(`tfoot`);t&&(e.some(o=>!o)?this._removeStickyStyle(t,[`bottom`]):this._addStickyStyle(t,`bottom`,0,!1))}},{injector:this._tableInjector})}destroy(){this._stickyColumnsReplayTimeout&&clearTimeout(this._stickyColumnsReplayTimeout),this._resizeObserver?.disconnect(),this._destroyed=!0}_removeStickyStyle(l,e){if(!l.classList.contains(this._stickCellCss))return;for(let o of e)l.style[o]=``,l.classList.remove(this._borderCellCss[o]);Ze.some(o=>e.indexOf(o)===-1&&l.style[o])?l.style.zIndex=this._getCalculatedZIndex(l):(l.style.zIndex=``,this._needsPositionStickyOnElement&&(l.style.position=``),l.classList.remove(this._stickCellCss))}_addStickyStyle(l,e,t,o){l.classList.add(this._stickCellCss),o&&l.classList.add(this._borderCellCss[e]),l.style[e]=`${t}px`,l.style.zIndex=this._getCalculatedZIndex(l),this._needsPositionStickyOnElement&&(l.style.cssText+=`position: -webkit-sticky; position: sticky; `)}_getCalculatedZIndex(l){let e={top:100,bottom:10,left:1,right:1},t=0;for(let o of Ze)l.style[o]&&(t+=e[o]);return t?`${t}`:``}_getCellWidths(l,e=!0){if(!e&&this._cachedCellWidths.length)return this._cachedCellWidths;let t=[],o=l.children;for(let r=0;r<o.length;r++){let a=o[r];t.push(this._retrieveElementSize(a).width)}return this._cachedCellWidths=t,t}_getStickyStartColumnPositions(l,e){let t=[],o=0;for(let r=0;r<l.length;r++)e[r]&&(t[r]=o,o+=l[r]);return t}_getStickyEndColumnPositions(l,e){let t=[],o=0;for(let r=l.length;r>0;r--)e[r]&&(t[r]=o,o+=l[r]);return t}_retrieveElementSize(l){let e=this._elemSizeCache.get(l);if(e)return e;let t=l.getBoundingClientRect(),o={width:t.width,height:t.height};return this._resizeObserver&&(this._elemSizeCache.set(l,o),this._resizeObserver.observe(l,{box:`border-box`})),o}_updateStickyColumnReplayQueue(l){this._removeFromStickyColumnReplayQueue(l.rows),this._stickyColumnsReplayTimeout||this._updatedStickyColumnsParamsToReplay.push(l)}_removeFromStickyColumnReplayQueue(l){let e=new Set(l);for(let t of this._updatedStickyColumnsParamsToReplay)t.rows=t.rows.filter(o=>!e.has(o));this._updatedStickyColumnsParamsToReplay=this._updatedStickyColumnsParamsToReplay.filter(t=>!!t.rows.length)}_updateCachedSizes(l){let e=!1;for(let t of l){let o=t.borderBoxSize?.length?{width:t.borderBoxSize[0].inlineSize,height:t.borderBoxSize[0].blockSize}:{width:t.contentRect.width,height:t.contentRect.height};o.width!==this._elemSizeCache.get(t.target)?.width&&ft(t.target)&&(e=!0),this._elemSizeCache.set(t.target,o)}e&&this._updatedStickyColumnsParamsToReplay.length&&(this._stickyColumnsReplayTimeout&&clearTimeout(this._stickyColumnsReplayTimeout),this._stickyColumnsReplayTimeout=setTimeout(()=>{if(!this._destroyed){for(let t of this._updatedStickyColumnsParamsToReplay)this.updateStickyColumns(t.rows,t.stickyStartStates,t.stickyEndStates,!0,!1);this._updatedStickyColumnsParamsToReplay=[],this._stickyColumnsReplayTimeout=null}},0))}};function ft(n){return[`cdk-cell`,`cdk-header-cell`,`cdk-footer-cell`].some(l=>n.classList.contains(l))}function Je(n){return Error(`Could not find column with id "${n}".`)}var q=new g(`STICKY_POSITIONING_LISTENER`);var ye=(()=>{class n{viewContainer=m($r);elementRef=m(oe$1);constructor(){let e=m(R);e._rowOutlet=this,e._outletAssigned()}static ɵfac=function(t){return new(t||n)};static ɵdir=we$1({type:n,selectors:[[``,`rowOutlet`,``]]})}return n})();var we=(()=>{class n{viewContainer=m($r);elementRef=m(oe$1);constructor(){let e=m(R);e._headerRowOutlet=this,e._outletAssigned()}static ɵfac=function(t){return new(t||n)};static ɵdir=we$1({type:n,selectors:[[``,`headerRowOutlet`,``]]})}return n})();var _e=(()=>{class n{viewContainer=m($r);elementRef=m(oe$1);constructor(){let e=m(R);e._footerRowOutlet=this,e._outletAssigned()}static ɵfac=function(t){return new(t||n)};static ɵdir=we$1({type:n,selectors:[[``,`footerRowOutlet`,``]]})}return n})();var Ce=(()=>{class n{viewContainer=m($r);elementRef=m(oe$1);constructor(){let e=m(R);e._noDataRowOutlet=this,e._outletAssigned()}static ɵfac=function(t){return new(t||n)};static ɵdir=we$1({type:n,selectors:[[``,`noDataRowOutlet`,``]]})}return n})();var De=(()=>{class n{_differs=m(zb);_changeDetectorRef=m(bC);_elementRef=m(oe$1);_dir=m(sx,{optional:!0});_platform=m(Se);_viewRepeater;_viewportRuler=m(V);_injector=m(K);_virtualScrollViewport=m(ge$1,{optional:!0,host:!0});_positionListener=m(q,{optional:!0})||m(q,{optional:!0,skipSelf:!0});_document=m(k);_data;_renderedRange;_onDestroy=new B;_renderRows;_renderChangeSubscription=null;_columnDefsByName=/* @__PURE__ */ new Map;_rowDefs;_headerRowDefs;_footerRowDefs;_dataDiffer;_defaultRowDef=null;_customColumnDefs=/* @__PURE__ */ new Set;_customRowDefs=/* @__PURE__ */ new Set;_customHeaderRowDefs=/* @__PURE__ */ new Set;_customFooterRowDefs=/* @__PURE__ */ new Set;_customNoDataRow=null;_headerRowDefChanged=!0;_footerRowDefChanged=!0;_stickyColumnStylesNeedReset=!0;_forceRecalculateCellWidths=!0;_cachedRenderRowsMap=/* @__PURE__ */ new Map;_rowDefsByView=/* @__PURE__ */ new WeakMap;_isNativeHtmlTable;_stickyStyler;stickyCssClass=`cdk-table-sticky`;needsPositionStickyOnElement=!0;_isServer;_isShowingNoDataRow=!1;_hasAllOutlets=!1;_hasInitialized=!1;_headerRowStickyUpdates=new B;_footerRowStickyUpdates=new B;_disableVirtualScrolling=!1;_getCellRole(){if(this._cellRoleInternal===void 0){let e=this._elementRef.nativeElement.getAttribute(`role`);return e===`grid`||e===`treegrid`?`gridcell`:`cell`}return this._cellRoleInternal}_cellRoleInternal=void 0;get trackBy(){return this._trackByFn}set trackBy(e){this._trackByFn=e}_trackByFn;get dataSource(){return this._dataSource}set dataSource(e){this._dataSource!==e&&(this._switchDataSource(e),this._changeDetectorRef.markForCheck())}_dataSource;_dataSourceChanges=new B;_dataStream=new B;get multiTemplateDataRows(){return this._multiTemplateDataRows}set multiTemplateDataRows(e){this._multiTemplateDataRows=e,this._rowOutlet&&this._rowOutlet.viewContainer.length&&(this._forceRenderDataRows(),this.updateStickyColumnStyles())}_multiTemplateDataRows=!1;get fixedLayout(){return this._virtualScrollEnabled()?!0:this._fixedLayout}set fixedLayout(e){this._fixedLayout=e,this._forceRecalculateCellWidths=!0,this._stickyColumnStylesNeedReset=!0}_fixedLayout=!1;recycleRows=!1;contentChanged=new ge$2;viewChange=new pn({start:0,end:Number.MAX_VALUE});_rowOutlet;_headerRowOutlet;_footerRowOutlet;_noDataRowOutlet;_contentColumnDefs;_contentRowDefs;_contentHeaderRowDefs;_contentFooterRowDefs;_noDataRow;get renderedRows(){return this._renderRows}constructor(){m(new Ea(`role`),{optional:!0})||this._elementRef.nativeElement.setAttribute(`role`,`table`),this._isServer=!this._platform.isBrowser,this._isNativeHtmlTable=this._elementRef.nativeElement.nodeName===`TABLE`,this._dataDiffer=this._differs.find([]).create((t,o)=>this.trackBy?this.trackBy(o.dataIndex,o.data):o)}ngOnInit(){this._setupStickyStyler(),this._viewportRuler.change().pipe(fo(this._onDestroy)).subscribe(()=>{this._forceRecalculateCellWidths=!0})}ngAfterContentInit(){this._viewRepeater=this.recycleRows||this._virtualScrollEnabled()?new ov:new g$1,this._virtualScrollEnabled()&&this._setupVirtualScrolling(this._virtualScrollViewport),this._hasInitialized=!0}ngAfterContentChecked(){this._canRender()&&this._render()}ngOnDestroy(){this._stickyStyler?.destroy(),[this._rowOutlet?.viewContainer,this._headerRowOutlet?.viewContainer,this._footerRowOutlet?.viewContainer,this._cachedRenderRowsMap,this._customColumnDefs,this._customRowDefs,this._customHeaderRowDefs,this._customFooterRowDefs,this._columnDefsByName].forEach(e=>{e?.clear()}),this._headerRowDefs=[],this._footerRowDefs=[],this._defaultRowDef=null,this._headerRowStickyUpdates.complete(),this._footerRowStickyUpdates.complete(),this._onDestroy.next(),this._onDestroy.complete(),t4(this.dataSource)&&this.dataSource.disconnect(this)}renderRows(){this._renderRows=this._getAllRenderRows();let e=this._dataDiffer.diff(this._renderRows);if(!e){this._updateNoDataRow(),this.contentChanged.next();return}let t=this._rowOutlet.viewContainer;this._viewRepeater.applyChanges(e,t,(o,r,a)=>this._getEmbeddedViewArgs(o.item,a),o=>o.item.data,o=>{if(o.operation===Ei.INSERTED&&o.context){this._renderCellTemplateForItem(o.record.item.rowDef,o.context);let r=t.get(o.record.currentIndex);this._rowDefsByView.set(r,o.record.item.rowDef)}}),e.forEachIdentityChange(o=>{let r=o.currentIndex,a=t.get(r);if(this._rowDefsByView.get(a)!==o.item.rowDef){t.remove(r);let s=this._renderRow(this._rowOutlet,o.item.rowDef,r,{$implicit:o.item.data});this._rowDefsByView.set(s,o.item.rowDef)}else a.context.$implicit=o.item.data}),this._updateRowIndexContext(),this._updateNoDataRow(),this.contentChanged.next(),this.updateStickyColumnStyles()}addColumnDef(e){this._customColumnDefs.add(e)}removeColumnDef(e){this._customColumnDefs.delete(e)}addRowDef(e){this._customRowDefs.add(e)}removeRowDef(e){this._customRowDefs.delete(e)}addHeaderRowDef(e){this._customHeaderRowDefs.add(e),this._headerRowDefChanged=!0}removeHeaderRowDef(e){this._customHeaderRowDefs.delete(e),this._headerRowDefChanged=!0}addFooterRowDef(e){this._customFooterRowDefs.add(e),this._footerRowDefChanged=!0}removeFooterRowDef(e){this._customFooterRowDefs.delete(e),this._footerRowDefChanged=!0}setNoDataRow(e){this._customNoDataRow=e}updateStickyHeaderRowStyles(){let e=this._getRenderedRows(this._headerRowOutlet);if(this._isNativeHtmlTable){let o=et(this._headerRowOutlet,`thead`);o&&(o.style.display=e.length?``:`none`)}let t=this._headerRowDefs.map(o=>o.sticky);this._stickyStyler.clearStickyPositioning(e,[`top`]),this._stickyStyler.stickRows(e,t,`top`),this._headerRowDefs.forEach(o=>o.resetStickyChanged())}updateStickyFooterRowStyles(){let e=this._getRenderedRows(this._footerRowOutlet);if(this._isNativeHtmlTable){let o=et(this._footerRowOutlet,`tfoot`);o&&(o.style.display=e.length?``:`none`)}let t=this._footerRowDefs.map(o=>o.sticky);this._stickyStyler.clearStickyPositioning(e,[`bottom`]),this._stickyStyler.stickRows(e,t,`bottom`),this._stickyStyler.updateStickyFooterContainer(this._elementRef.nativeElement,t),this._footerRowDefs.forEach(o=>o.resetStickyChanged())}updateStickyColumnStyles(){let e=this._getRenderedRows(this._headerRowOutlet),t=this._getRenderedRows(this._rowOutlet),o=this._getRenderedRows(this._footerRowOutlet);(this._isNativeHtmlTable&&!this.fixedLayout||this._stickyColumnStylesNeedReset)&&(this._stickyStyler.clearStickyPositioning([...e,...t,...o],[`left`,`right`]),this._stickyColumnStylesNeedReset=!1),e.forEach((r,a)=>{this._addStickyColumnStyles([r],this._headerRowDefs[a])}),this._rowDefs.forEach(r=>{let a=[];for(let s=0;s<t.length;s++)this._renderRows[s].rowDef===r&&a.push(t[s]);this._addStickyColumnStyles(a,r)}),o.forEach((r,a)=>{this._addStickyColumnStyles([r],this._footerRowDefs[a])}),Array.from(this._columnDefsByName.values()).forEach(r=>r.resetStickyChanged())}stickyColumnsUpdated(e){this._positionListener?.stickyColumnsUpdated(e)}stickyEndColumnsUpdated(e){this._positionListener?.stickyEndColumnsUpdated(e)}stickyHeaderRowsUpdated(e){this._headerRowStickyUpdates.next(e),this._positionListener?.stickyHeaderRowsUpdated(e)}stickyFooterRowsUpdated(e){this._footerRowStickyUpdates.next(e),this._positionListener?.stickyFooterRowsUpdated(e)}_outletAssigned(){!this._hasAllOutlets&&this._rowOutlet&&this._headerRowOutlet&&this._footerRowOutlet&&this._noDataRowOutlet&&(this._hasAllOutlets=!0,this._canRender()&&this._render())}_canRender(){return this._hasAllOutlets&&this._hasInitialized}_render(){this._cacheRowDefs(),this._cacheColumnDefs(),!this._headerRowDefs.length&&!this._footerRowDefs.length&&this._rowDefs.length;let t=this._renderUpdatedColumns()||this._headerRowDefChanged||this._footerRowDefChanged;this._stickyColumnStylesNeedReset=this._stickyColumnStylesNeedReset||t,this._forceRecalculateCellWidths=t,this._headerRowDefChanged&&(this._forceRenderHeaderRows(),this._headerRowDefChanged=!1),this._footerRowDefChanged&&(this._forceRenderFooterRows(),this._footerRowDefChanged=!1),this.dataSource&&this._rowDefs.length>0&&!this._renderChangeSubscription?this._observeRenderChanges():this._stickyColumnStylesNeedReset&&this.updateStickyColumnStyles(),this._checkStickyStates()}_getAllRenderRows(){if(!Array.isArray(this._data)||!this._renderedRange)return[];let e=[],t=Math.min(this._data.length,this._renderedRange.end),o=this._cachedRenderRowsMap;this._cachedRenderRowsMap=/* @__PURE__ */ new Map;for(let r=this._renderedRange.start;r<t;r++){let a=this._data[r],s=this._getRenderRowsForData(a,r,o.get(a));this._cachedRenderRowsMap.has(a)||this._cachedRenderRowsMap.set(a,/* @__PURE__ */ new WeakMap);for(let i=0;i<s.length;i++){let c=s[i],u=this._cachedRenderRowsMap.get(c.data);u.has(c.rowDef)?u.get(c.rowDef).push(c):u.set(c.rowDef,[c]),e.push(c)}}return e}_getRenderRowsForData(e,t,o){return this._getRowDefs(e,t).map(a=>{let s=o&&o.has(a)?o.get(a):[];if(s.length){let i=s.shift();return i.dataIndex=t,i}else return{data:e,rowDef:a,dataIndex:t}})}_cacheColumnDefs(){this._columnDefsByName.clear(),ne(this._getOwnDefs(this._contentColumnDefs),this._customColumnDefs).forEach(t=>{this._columnDefsByName.has(t.name),this._columnDefsByName.set(t.name,t)})}_cacheRowDefs(){this._headerRowDefs=ne(this._getOwnDefs(this._contentHeaderRowDefs),this._customHeaderRowDefs),this._footerRowDefs=ne(this._getOwnDefs(this._contentFooterRowDefs),this._customFooterRowDefs),this._rowDefs=ne(this._getOwnDefs(this._contentRowDefs),this._customRowDefs);let e=this._rowDefs.filter(t=>!t.when);this._defaultRowDef=e[0]}_renderUpdatedColumns(){let e=(a,s)=>{let i=!!s.getColumnsDiff();return a||i},t=this._rowDefs.reduce(e,!1);t&&this._forceRenderDataRows();let o=this._headerRowDefs.reduce(e,!1);o&&this._forceRenderHeaderRows();let r=this._footerRowDefs.reduce(e,!1);return r&&this._forceRenderFooterRows(),t||o||r}_switchDataSource(e){this._data=[],t4(this.dataSource)&&this.dataSource.disconnect(this),this._renderChangeSubscription&&(this._renderChangeSubscription.unsubscribe(),this._renderChangeSubscription=null),e||(this._dataDiffer&&this._dataDiffer.diff([]),this._rowOutlet&&this._rowOutlet.viewContainer.clear()),this._dataSource=e}_observeRenderChanges(){if(!this.dataSource)return;let e;t4(this.dataSource)?e=this.dataSource.connect(this):Nv(this.dataSource)?e=this.dataSource:Array.isArray(this.dataSource)&&(e=Ue(this.dataSource)),this._renderChangeSubscription=uc([e,this.viewChange]).pipe(fo(this._onDestroy)).subscribe(([t,o])=>{this._data=t||[],this._renderedRange=o,this._dataStream.next(t),this.renderRows()})}_forceRenderHeaderRows(){this._headerRowOutlet.viewContainer.length>0&&this._headerRowOutlet.viewContainer.clear(),this._headerRowDefs.forEach((e,t)=>this._renderRow(this._headerRowOutlet,e,t)),this.updateStickyHeaderRowStyles()}_forceRenderFooterRows(){this._footerRowOutlet.viewContainer.length>0&&this._footerRowOutlet.viewContainer.clear(),this._footerRowDefs.forEach((e,t)=>this._renderRow(this._footerRowOutlet,e,t)),this.updateStickyFooterRowStyles()}_addStickyColumnStyles(e,t){let o=Array.from(t?.columns||[]).map(s=>{let i=this._columnDefsByName.get(s);if(!i)throw Je(s);return i}),r=o.map(s=>s.sticky),a=o.map(s=>s.stickyEnd);this._stickyStyler.updateStickyColumns(e,r,a,!this.fixedLayout||this._forceRecalculateCellWidths)}_getRenderedRows(e){let t=[];for(let o=0;o<e.viewContainer.length;o++){let r=e.viewContainer.get(o);t.push(r.rootNodes[0])}return t}_getRowDefs(e,t){if(this._rowDefs.length===1)return[this._rowDefs[0]];let o=[];if(this.multiTemplateDataRows)o=this._rowDefs.filter(r=>!r.when||r.when(t,e));else{let r=this._rowDefs.find(a=>a.when&&a.when(t,e))||this._defaultRowDef;r&&o.push(r)}return o.length,o}_getEmbeddedViewArgs(e,t){let o=e.rowDef,r={$implicit:e.data};return{templateRef:o.template,context:r,index:t}}_renderRow(e,t,o,r={}){let a=e.viewContainer.createEmbeddedView(t.template,r,o);return this._renderCellTemplateForItem(t,r),a}_renderCellTemplateForItem(e,t){for(let o of this._getCellTemplates(e))z.mostRecentCellOutlet&&z.mostRecentCellOutlet._viewContainer.createEmbeddedView(o,t);this._changeDetectorRef.markForCheck()}_updateRowIndexContext(){let e=this._rowOutlet.viewContainer;for(let t=0,o=e.length;t<o;t++){let a=e.get(t).context;a.count=o,a.first=t===0,a.last=t===o-1,a.even=t%2===0,a.odd=!a.even,this.multiTemplateDataRows?(a.dataIndex=this._renderRows[t].dataIndex,a.renderIndex=t):a.index=this._renderRows[t].dataIndex}}_getCellTemplates(e){return!e||!e.columns?[]:Array.from(e.columns,t=>{let o=this._columnDefsByName.get(t);if(!o)throw Je(t);return e.extractCellTemplate(o)})}_forceRenderDataRows(){this._dataDiffer.diff([]),this._rowOutlet.viewContainer.clear(),this.renderRows()}_checkStickyStates(){let e=(t,o)=>t||o.hasStickyChanged();this._headerRowDefs.reduce(e,!1)&&this.updateStickyHeaderRowStyles(),this._footerRowDefs.reduce(e,!1)&&this.updateStickyFooterRowStyles(),Array.from(this._columnDefsByName.values()).reduce(e,!1)&&(this._stickyColumnStylesNeedReset=!0,this.updateStickyColumnStyles())}_setupStickyStyler(){let e=this._dir?this._dir.value:`ltr`,t=this._injector;this._stickyStyler=new he(this._isNativeHtmlTable,this.stickyCssClass,this._platform.isBrowser,this.needsPositionStickyOnElement,e,this,t),(this._dir?this._dir.change:Ue()).pipe(fo(this._onDestroy)).subscribe(o=>{this._stickyStyler.direction=o,this.updateStickyColumnStyles()})}_setupVirtualScrolling(e){let t=typeof requestAnimationFrame<`u`?Dv:Ev;this.viewChange.next({start:0,end:0}),e.renderedRangeStream.pipe(Hv(0,t),fo(this._onDestroy)).subscribe(this.viewChange),e.attach({dataStream:this._dataStream,measureRangeSize:(o,r)=>this._measureRangeSize(o,r)}),uc([e.renderedContentOffset,this._headerRowStickyUpdates]).pipe(fo(this._onDestroy)).subscribe(([o,r])=>{if(!(!r.sizes||!r.offsets||!r.elements))for(let a=0;a<r.elements.length;a++){let s=r.elements[a];if(s){let i=r.offsets[a],c=o!==0?Math.max(o-i,i):-i;for(let u of s)u.style.top=`${-c}px`}}}),uc([e.renderedContentOffset,this._footerRowStickyUpdates]).pipe(fo(this._onDestroy)).subscribe(([o,r])=>{if(!(!r.sizes||!r.offsets||!r.elements))for(let a=0;a<r.elements.length;a++){let s=r.elements[a];if(s)for(let i of s)i.style.bottom=`${o+r.offsets[a]}px`}})}_getOwnDefs(e){return e.filter(t=>!t._table||t._table===this)}_updateNoDataRow(){let e=this._customNoDataRow||this._noDataRow;if(!e)return;let t=this._rowOutlet.viewContainer.length===0;if(t===this._isShowingNoDataRow)return;let o=this._noDataRowOutlet.viewContainer;if(t){let r=o.createEmbeddedView(e.templateRef),a=r.rootNodes[0];if(r.rootNodes.length===1&&a?.nodeType===this._document.ELEMENT_NODE){a.setAttribute(`role`,`row`),a.classList.add(...e._contentClassNames);let s=a.querySelectorAll(e._cellSelector);for(let i=0;i<s.length;i++)s[i].classList.add(...e._cellClassNames)}}else o.clear();this._isShowingNoDataRow=t,this._changeDetectorRef.markForCheck()}_measureRangeSize(e,t){if(e.start>=e.end||t!==`vertical`)return 0;let o=this.viewChange.value,r=this._rowOutlet.viewContainer;e.start<o.start||(e.end,o.end);let a=e.start-o.start,s=e.end-e.start,i,c;for(let p=0;p<s;p++){let g=r.get(p+a);if(g&&g.rootNodes.length){i=c=g.rootNodes[0];break}}for(let p=s-1;p>-1;p--){let g=r.get(p+a);if(g&&g.rootNodes.length){c=g.rootNodes[g.rootNodes.length-1];break}}let u=i?.getBoundingClientRect?.(),m=c?.getBoundingClientRect?.();return u&&m?m.bottom-u.top:0}_virtualScrollEnabled(){return!this._disableVirtualScrolling&&this._virtualScrollViewport!=null}static ɵfac=function(t){return new(t||n)};static ɵcmp=(function(){let e=[[[`caption`]],[[`colgroup`],[`col`]],`*`],t=[`caption`,`colgroup, col`,`*`];function o(s,i){s&1&&me$1(0,2)}function r(s,i){s&1&&(ta(0,`thead`,0),eb(1,1),fd(),ta(2,`tbody`,0),eb(3,2)(4,3),fd(),ta(5,`tfoot`,0),eb(6,4),fd())}function a(s,i){s&1&&eb(0,1)(1,2)(2,3)(3,4)}return _e$1({type:n,selectors:[[`cdk-table`],[`table`,`cdk-table`,``]],contentQueries:function(i,c,u){if(i&1&&ib(u,se,5)(u,A,5)(u,ie,5)(u,Y,5)(u,fe,5),i&2){let m;Zw(m=Yw())&&(c._noDataRow=m.first),Zw(m=Yw())&&(c._contentColumnDefs=m),Zw(m=Yw())&&(c._contentRowDefs=m),Zw(m=Yw())&&(c._contentHeaderRowDefs=m),Zw(m=Yw())&&(c._contentFooterRowDefs=m)}},hostAttrs:[1,`cdk-table`],hostVars:2,hostBindings:function(i,c){i&2&&Pe(`cdk-table-fixed-layout`,c.fixedLayout)},inputs:{trackBy:`trackBy`,dataSource:`dataSource`,multiTemplateDataRows:[2,`multiTemplateDataRows`,`multiTemplateDataRows`,Le],fixedLayout:[2,`fixedLayout`,`fixedLayout`,Le],recycleRows:[2,`recycleRows`,`recycleRows`,Le]},outputs:{contentChanged:`contentChanged`},exportAs:[`cdkTable`],features:[Rb([{provide:R,useExisting:n},{provide:q,useValue:null}])],ngContentSelectors:t,decls:5,vars:2,consts:[[`role`,`rowgroup`],[`headerRowOutlet`,``],[`rowOutlet`,``],[`noDataRowOutlet`,``],[`footerRowOutlet`,``]],template:function(i,c){i&1&&(Rt(e),me$1(0),me$1(1,1),Jn(2,o,1,0),Jn(3,r,7,0)(4,a,4,0)),i&2&&(qn(2),er(c._isServer?2:-1),qn(),er(c._isNativeHtmlTable?3:4))},dependencies:[we,ye,Ce,_e],styles:[`.cdk-table-fixed-layout {
  table-layout: fixed;
}
`],encapsulation:2,changeDetection:1})})()}return n})();function ne(n,l){return n.concat(Array.from(l))}function et(n,l){let e=l.toUpperCase(),t=n.viewContainer.element.nativeElement;for(;t;){let o=t.nodeType===1?t.nodeName:null;if(o===e)return t;if(o===`TABLE`)break;t=t.parentNode}return null}var Xt=(()=>{class n extends De{stickyCssClass=`mat-mdc-table-sticky`;needsPositionStickyOnElement=!1;static ɵfac=(()=>{let e;return function(o){return(e||(e=ih(n)))(o||n)}})();static ɵcmp=(function(){let e=[[[`caption`]],[[`colgroup`],[`col`]],`*`],t=[`caption`,`colgroup, col`,`*`];function o(s,i){s&1&&me$1(0,2)}function r(s,i){s&1&&(ta(0,`thead`,0),eb(1,1),fd(),ta(2,`tbody`,2),eb(3,3)(4,4),fd(),ta(5,`tfoot`,0),eb(6,5),fd())}function a(s,i){s&1&&eb(0,1)(1,3)(2,4)(3,5)}return _e$1({type:n,selectors:[[`mat-table`],[`table`,`mat-table`,``]],hostAttrs:[1,`mat-mdc-table`,`mdc-data-table__table`],hostVars:2,hostBindings:function(i,c){i&2&&Pe(`mat-table-fixed-layout`,c.fixedLayout)},exportAs:[`matTable`],features:[Rb([{provide:De,useExisting:n},{provide:R,useExisting:n},{provide:q,useValue:null}]),an$1],ngContentSelectors:t,decls:5,vars:2,consts:[[`role`,`rowgroup`],[`headerRowOutlet`,``],[`role`,`rowgroup`,1,`mdc-data-table__content`],[`rowOutlet`,``],[`noDataRowOutlet`,``],[`footerRowOutlet`,``]],template:function(i,c){i&1&&(Rt(e),me$1(0),me$1(1,1),Jn(2,o,1,0),Jn(3,r,7,0)(4,a,4,0)),i&2&&(qn(2),er(c._isServer?2:-1),qn(),er(c._isNativeHtmlTable?3:4))},dependencies:[we,ye,Ce,_e],styles:[`.mat-mdc-table-sticky {
  position: sticky !important;
}

mat-table {
  display: block;
}

mat-header-row {
  min-height: var(--%NS%mat-table-header-container-height, 56px);
}

mat-row {
  min-height: var(--%NS%mat-table-row-item-container-height, 52px);
}

mat-footer-row {
  min-height: var(--%NS%mat-table-footer-container-height, 52px);
}

mat-row, mat-header-row, mat-footer-row {
  display: flex;
  border-width: 0;
  border-bottom-width: 1px;
  border-style: solid;
  align-items: center;
  box-sizing: border-box;
}

mat-cell:first-of-type, mat-header-cell:first-of-type, mat-footer-cell:first-of-type {
  padding-left: 24px;
}
[dir=rtl] mat-cell:first-of-type:not(:only-of-type), [dir=rtl] mat-header-cell:first-of-type:not(:only-of-type), [dir=rtl] mat-footer-cell:first-of-type:not(:only-of-type) {
  padding-left: 0;
  padding-right: 24px;
}
mat-cell:last-of-type, mat-header-cell:last-of-type, mat-footer-cell:last-of-type {
  padding-right: 24px;
}
[dir=rtl] mat-cell:last-of-type:not(:only-of-type), [dir=rtl] mat-header-cell:last-of-type:not(:only-of-type), [dir=rtl] mat-footer-cell:last-of-type:not(:only-of-type) {
  padding-right: 0;
  padding-left: 24px;
}

mat-cell, mat-header-cell, mat-footer-cell {
  flex: 1;
  display: flex;
  align-items: center;
  overflow: hidden;
  word-wrap: break-word;
  min-height: inherit;
}

.mat-mdc-table {
  min-width: 100%;
  border: 0;
  border-spacing: 0;
  table-layout: auto;
  white-space: normal;
  background-color: var(--%NS%mat-table-background-color, var(--%NS%mat-sys-surface));
}

.mat-table-fixed-layout {
  table-layout: fixed;
}

.mdc-data-table__cell {
  box-sizing: border-box;
  overflow: hidden;
  text-align: start;
  text-overflow: ellipsis;
}

.mdc-data-table__cell,
.mdc-data-table__header-cell {
  padding: 0 16px;
}

.mat-mdc-header-row {
  -moz-osx-font-smoothing: grayscale;
  -webkit-font-smoothing: antialiased;
  height: var(--%NS%mat-table-header-container-height, 56px);
  color: var(--%NS%mat-table-header-headline-color, var(--%NS%mat-sys-on-surface, rgba(0, 0, 0, 0.87)));
  font-family: var(--%NS%mat-table-header-headline-font, var(--%NS%mat-sys-title-small-font, Roboto, sans-serif));
  line-height: var(--%NS%mat-table-header-headline-line-height, var(--%NS%mat-sys-title-small-line-height));
  font-size: var(--%NS%mat-table-header-headline-size, var(--%NS%mat-sys-title-small-size, 14px));
  font-weight: var(--%NS%mat-table-header-headline-weight, var(--%NS%mat-sys-title-small-weight, 500));
}

.mat-mdc-row {
  height: var(--%NS%mat-table-row-item-container-height, 52px);
  color: var(--%NS%mat-table-row-item-label-text-color, var(--%NS%mat-sys-on-surface, rgba(0, 0, 0, 0.87)));
}

.mat-mdc-row,
.mdc-data-table__content {
  -moz-osx-font-smoothing: grayscale;
  -webkit-font-smoothing: antialiased;
  font-family: var(--%NS%mat-table-row-item-label-text-font, var(--%NS%mat-sys-body-medium-font, Roboto, sans-serif));
  line-height: var(--%NS%mat-table-row-item-label-text-line-height, var(--%NS%mat-sys-body-medium-line-height));
  font-size: var(--%NS%mat-table-row-item-label-text-size, var(--%NS%mat-sys-body-medium-size, 14px));
  font-weight: var(--%NS%mat-table-row-item-label-text-weight, var(--%NS%mat-sys-body-medium-weight));
}

.mat-mdc-footer-row {
  -moz-osx-font-smoothing: grayscale;
  -webkit-font-smoothing: antialiased;
  height: var(--%NS%mat-table-footer-container-height, 52px);
  color: var(--%NS%mat-table-row-item-label-text-color, var(--%NS%mat-sys-on-surface, rgba(0, 0, 0, 0.87)));
  font-family: var(--%NS%mat-table-footer-supporting-text-font, var(--%NS%mat-sys-body-medium-font, Roboto, sans-serif));
  line-height: var(--%NS%mat-table-footer-supporting-text-line-height, var(--%NS%mat-sys-body-medium-line-height));
  font-size: var(--%NS%mat-table-footer-supporting-text-size, var(--%NS%mat-sys-body-medium-size, 14px));
  font-weight: var(--%NS%mat-table-footer-supporting-text-weight, var(--%NS%mat-sys-body-medium-weight));
  letter-spacing: var(--%NS%mat-table-footer-supporting-text-tracking, var(--%NS%mat-sys-body-medium-tracking));
}

.mat-mdc-header-cell {
  border-bottom-color: var(--%NS%mat-table-row-item-outline-color, var(--%NS%mat-sys-outline, rgba(0, 0, 0, 0.12)));
  border-bottom-width: var(--%NS%mat-table-row-item-outline-width, 1px);
  border-bottom-style: solid;
  letter-spacing: var(--%NS%mat-table-header-headline-tracking, var(--%NS%mat-sys-title-small-tracking));
  font-weight: inherit;
  line-height: inherit;
  box-sizing: border-box;
  text-overflow: ellipsis;
  overflow: hidden;
  outline: none;
  text-align: start;
}
.mdc-data-table__row:last-child > .mat-mdc-header-cell {
  border-bottom: none;
}

.mat-mdc-cell {
  border-bottom-color: var(--%NS%mat-table-row-item-outline-color, var(--%NS%mat-sys-outline, rgba(0, 0, 0, 0.12)));
  border-bottom-width: var(--%NS%mat-table-row-item-outline-width, 1px);
  border-bottom-style: solid;
  letter-spacing: var(--%NS%mat-table-row-item-label-text-tracking, var(--%NS%mat-sys-body-medium-tracking));
  line-height: inherit;
}
.mdc-data-table__row:last-child > .mat-mdc-cell {
  border-bottom: none;
}

.mat-mdc-footer-cell {
  letter-spacing: var(--%NS%mat-table-row-item-label-text-tracking, var(--%NS%mat-sys-body-medium-tracking));
}

mat-row.mat-mdc-row,
mat-header-row.mat-mdc-header-row,
mat-footer-row.mat-mdc-footer-row {
  border-bottom: none;
}

.mat-mdc-table tbody,
.mat-mdc-table tfoot,
.mat-mdc-table thead,
.mat-mdc-cell,
.mat-mdc-footer-cell,
.mat-mdc-header-row,
.mat-mdc-row,
.mat-mdc-footer-row,
.mat-mdc-table .mat-mdc-header-cell {
  background: inherit;
}

.mat-mdc-table mat-header-row.mat-mdc-header-row,
.mat-mdc-table mat-row.mat-mdc-row,
.mat-mdc-table mat-footer-row.mat-mdc-footer-cell {
  height: unset;
}

mat-header-cell.mat-mdc-header-cell,
mat-cell.mat-mdc-cell,
mat-footer-cell.mat-mdc-footer-cell {
  align-self: stretch;
}
`],encapsulation:2,changeDetection:1})})()}return n})();var Gt=(()=>{class n extends re{static ɵfac=(()=>{let e;return function(o){return(e||(e=ih(n)))(o||n)}})();static ɵdir=we$1({type:n,selectors:[[``,`matCellDef`,``]],features:[Rb([{provide:re,useExisting:n}]),an$1]})}return n})();var Zt=(()=>{class n extends ae{static ɵfac=(()=>{let e;return function(o){return(e||(e=ih(n)))(o||n)}})();static ɵdir=we$1({type:n,selectors:[[``,`matHeaderCellDef`,``]],features:[Rb([{provide:ae,useExisting:n}]),an$1]})}return n})();var Jt=(()=>{class n extends A{get name(){return this._name}set name(e){this._setNameInput(e)}_updateColumnCssClassName(){super._updateColumnCssClassName(),this._columnCssClassName.push(`mat-column-${this.cssClassFriendlyName}`)}static ɵfac=(()=>{let e;return function(o){return(e||(e=ih(n)))(o||n)}})();static ɵdir=we$1({type:n,selectors:[[``,`matColumnDef`,``]],inputs:{name:[0,`matColumnDef`,`name`]},features:[Rb([{provide:A,useExisting:n}]),an$1]})}return n})();var en=(()=>{class n extends rt{static ɵfac=(()=>{let e;return function(o){return(e||(e=ih(n)))(o||n)}})();static ɵdir=we$1({type:n,selectors:[[`mat-header-cell`],[`th`,`mat-header-cell`,``]],hostAttrs:[`role`,`columnheader`,1,`mat-mdc-header-cell`,`mdc-data-table__header-cell`],features:[an$1]})}return n})();var tn=(()=>{class n extends at{static ɵfac=(()=>{let e;return function(o){return(e||(e=ih(n)))(o||n)}})();static ɵdir=we$1({type:n,selectors:[[`mat-cell`],[`td`,`mat-cell`,``]],hostAttrs:[1,`mat-mdc-cell`,`mdc-data-table__cell`],features:[an$1]})}return n})();var nn=(()=>{class n extends Y{static ɵfac=(()=>{let e;return function(o){return(e||(e=ih(n)))(o||n)}})();static ɵdir=we$1({type:n,selectors:[[``,`matHeaderRowDef`,``]],inputs:{columns:[0,`matHeaderRowDef`,`columns`],sticky:[2,`matHeaderRowDefSticky`,`sticky`,Le]},features:[Rb([{provide:Y,useExisting:n}]),an$1]})}return n})();var on=(()=>{class n extends ie{static ɵfac=(()=>{let e;return function(o){return(e||(e=ih(n)))(o||n)}})();static ɵdir=we$1({type:n,selectors:[[``,`matRowDef`,``]],inputs:{columns:[0,`matRowDefColumns`,`columns`],when:[0,`matRowDefWhen`,`when`]},features:[Rb([{provide:ie,useExisting:n}]),an$1]})}return n})();var rn=(()=>{class n extends pe{static ɵfac=(()=>{let e;return function(o){return(e||(e=ih(n)))(o||n)}})();static ɵcmp=_e$1({type:n,selectors:[[`mat-header-row`],[`tr`,`mat-header-row`,``]],hostAttrs:[`role`,`row`,1,`mat-mdc-header-row`,`mdc-data-table__header-row`],exportAs:[`matHeaderRow`],features:[Rb([{provide:pe,useExisting:n}]),an$1],decls:1,vars:0,consts:[[`cdkCellOutlet`,``]],template:function(t,o){t&1&&eb(0,0)},dependencies:[z],encapsulation:2,changeDetection:1})}return n})();var an=(()=>{class n extends ge{static ɵfac=(()=>{let e;return function(o){return(e||(e=ih(n)))(o||n)}})();static ɵcmp=_e$1({type:n,selectors:[[`mat-row`],[`tr`,`mat-row`,``]],hostAttrs:[`role`,`row`,1,`mat-mdc-row`,`mdc-data-table__row`],exportAs:[`matRow`],features:[Rb([{provide:ge,useExisting:n}]),an$1],decls:1,vars:0,consts:[[`cdkCellOutlet`,``]],template:function(t,o){t&1&&eb(0,0)},dependencies:[z],encapsulation:2,changeDetection:1})}return n})();var sn=(()=>{class n extends se{_cellSelector=`td, mat-cell, [mat-cell], .mat-cell`;constructor(){super(),this._contentClassNames.push(`mat-mdc-no-data-row`,`mat-mdc-row`,`mdc-data-table__row`),this._cellClassNames.push(`mat-mdc-cell`,`mdc-data-table__cell`,`mat-no-data-cell`)}static ɵfac=function(t){return new(t||n)};static ɵdir=we$1({type:n,selectors:[[`ng-template`,`matNoDataRow`,``]],features:[Rb([{provide:se,useExisting:n}]),an$1]})}return n})();var ln=(()=>{class n{static ɵfac=function(t){return new(t||n)};static ɵmod=Fe({type:n});static ɵinj=Te({imports:[Ya]})}return n})();var it=new g(`MAT_SORT_DEFAULT_OPTIONS`);var pt=(()=>{class n{_defaultOptions;_initializedStream=new ro(1);sortables=/* @__PURE__ */ new Map;_stateChanges=new B;active;start=`asc`;get direction(){return this._direction}set direction(e){this._direction=e}_direction=``;disableClear;disabled=!1;sortChange=new ge$2;initialized=this._initializedStream;constructor(e){this._defaultOptions=e}register(e){this.sortables.set(e.id,e)}deregister(e){this.sortables.delete(e.id)}sort(e){this.active!=e.id?(this.active=e.id,this.direction=e.start?e.start:this.start):this.direction=this.getNextSortDirection(e),this.sortChange.emit({active:this.active,direction:this.direction})}getNextSortDirection(e){if(!e)return``;let t=e?.disableClear??this.disableClear??!!this._defaultOptions?.disableClear,o=gt(e.start||this.start,t),r=o.indexOf(this.direction)+1;return r>=o.length&&(r=0),o[r]}ngOnInit(){this._initializedStream.next()}ngOnChanges(){this._stateChanges.next()}ngOnDestroy(){this._stateChanges.complete(),this._initializedStream.complete()}static ɵfac=function(t){return new(t||n)(Kn(it,8))};static ɵdir=we$1({type:n,selectors:[[``,`matSort`,``]],hostAttrs:[1,`mat-sort`],inputs:{active:[0,`matSortActive`,`active`],start:[0,`matSortStart`,`start`],direction:[0,`matSortDirection`,`direction`],disableClear:[2,`matSortDisableClear`,`disableClear`,Le],disabled:[2,`matSortDisabled`,`disabled`,Le]},outputs:{sortChange:`matSortChange`},exportAs:[`matSort`],features:[oa]})}return n})();function gt(n,l){let e=[`asc`,`desc`];return n==`desc`&&e.reverse(),l||e.push(``),e}var Tn=(()=>{class n{_sort=m(pt,{optional:!0});_columnDef=m(A,{optional:!0});_changeDetectorRef=m(bC);_focusMonitor=m(Va);_elementRef=m(oe$1);_ariaDescriber=m(Xz,{optional:!0});_renderChanges;_animationsDisabled=Qr();_recentlyCleared=Tt(null);_sortButton;id;arrowPosition=`after`;start;disabled=!1;get sortActionDescription(){return this._sortActionDescription}set sortActionDescription(e){this._updateSortActionDescription(e)}_sortActionDescription=`Sort`;disableClear;constructor(){m(Pt).load(Ky);let e=m(it,{optional:!0});this._sort,e?.arrowPosition&&(this.arrowPosition=e?.arrowPosition)}ngOnInit(){!this.id&&this._columnDef&&(this.id=this._columnDef.name),this._sort.register(this),this._renderChanges=Vv(this._sort._stateChanges,this._sort.sortChange).subscribe(()=>this._changeDetectorRef.markForCheck()),this._sortButton=this._elementRef.nativeElement.querySelector(`.mat-sort-header-container`),this._updateSortActionDescription(this._sortActionDescription)}ngAfterViewInit(){this._focusMonitor.monitor(this._elementRef,!0).subscribe(()=>{Promise.resolve().then(()=>this._recentlyCleared.set(null))})}ngOnDestroy(){this._focusMonitor.stopMonitoring(this._elementRef),this._sort.deregister(this),this._renderChanges?.unsubscribe(),this._sortButton&&this._ariaDescriber?.removeDescription(this._sortButton,this._sortActionDescription)}_toggleOnInteraction(){if(!this._isDisabled()){let e=this._isSorted(),t=this._sort.direction;this._sort.sort(this),this._recentlyCleared.set(e&&!this._isSorted()?t:null)}}_handleKeydown(e){(e.keyCode===32||e.keyCode===13)&&(e.preventDefault(),this._toggleOnInteraction())}_isSorted(){return this._sort.active==this.id&&(this._sort.direction===`asc`||this._sort.direction===`desc`)}_isDisabled(){return this._sort.disabled||this.disabled}_getAriaSortAttribute(){return this._isSorted()?this._sort.direction==`asc`?`ascending`:`descending`:`none`}_renderArrow(){return!this._isDisabled()||this._isSorted()}_updateSortActionDescription(e){this._sortButton&&(this._ariaDescriber?.removeDescription(this._sortButton,this._sortActionDescription),this._ariaDescriber?.describe(this._sortButton,e)),this._sortActionDescription=e}static ɵfac=function(t){return new(t||n)};static ɵcmp=(function(){let e=[`*`,[[``,`matSortHeaderIcon`,``]]],t=[`*`,`[matSortHeaderIcon]`];function o(a,s){a&1&&(Vp(),Ze$1(0,`svg`,3),Ke(1,`path`,4),Ye())}function r(a,s){a&1&&(Ze$1(0,`div`,2),me$1(1,1,null,o,2,0),Ye())}return _e$1({type:n,selectors:[[``,`mat-sort-header`,``]],hostAttrs:[1,`mat-sort-header`],hostVars:3,hostBindings:function(s,i){s&1&&nb(`click`,function(){return i._toggleOnInteraction()})(`keydown`,function(u){return i._handleKeydown(u)})(`mouseleave`,function(){return i._recentlyCleared.set(null)}),s&2&&(Xn(`aria-sort`,i._getAriaSortAttribute()),Pe(`mat-sort-header-disabled`,i._isDisabled()))},inputs:{id:[0,`mat-sort-header`,`id`],arrowPosition:`arrowPosition`,start:`start`,disabled:[2,`disabled`,`disabled`,Le],sortActionDescription:`sortActionDescription`,disableClear:[2,`disableClear`,`disableClear`,Le]},exportAs:[`matSortHeader`],ngContentSelectors:t,decls:4,vars:17,consts:[[1,`mat-sort-header-container`,`mat-focus-indicator`],[1,`mat-sort-header-content`],[1,`mat-sort-header-arrow`],[`viewBox`,`0 -960 960 960`,`focusable`,`false`,`aria-hidden`,`true`],[`d`,`M440-240v-368L296-464l-56-56 240-240 240 240-56 56-144-144v368h-80Z`]],template:function(s,i){s&1&&(Rt(e),Ze$1(0,`div`,0)(1,`div`,1),me$1(2),Ye(),Jn(3,r,3,0,`div`,2),Ye()),s&2&&(Pe(`mat-sort-header-sorted`,i._isSorted())(`mat-sort-header-position-before`,i.arrowPosition===`before`)(`mat-sort-header-descending`,i._sort.direction===`desc`)(`mat-sort-header-ascending`,i._sort.direction===`asc`)(`mat-sort-header-recently-cleared-ascending`,i._recentlyCleared()===`asc`)(`mat-sort-header-recently-cleared-descending`,i._recentlyCleared()===`desc`)(`mat-sort-header-animations-disabled`,i._animationsDisabled),Xn(`tabindex`,i._isDisabled()?null:0)(`role`,i._isDisabled()?null:`button`),qn(3),er(i._renderArrow()?3:-1))},styles:[`.mat-sort-header {
  cursor: pointer;
}

.mat-sort-header-disabled {
  cursor: default;
}

.mat-sort-header-container {
  display: flex;
  align-items: center;
  letter-spacing: normal;
  outline: 0;
}
[mat-sort-header].cdk-keyboard-focused .mat-sort-header-container, [mat-sort-header].cdk-program-focused .mat-sort-header-container {
  border-bottom: var(--%NS%mat-focus-indicator-fallback-border-style, solid) 1px currentColor;
}
.mat-sort-header-container::before {
  margin: calc(calc(var(--%NS%mat-focus-indicator-border-width, 3px) + 4px) * -1);
}

.mat-sort-header-content {
  display: flex;
  align-items: center;
}

.mat-sort-header-position-before {
  flex-direction: row-reverse;
}

@keyframes _mat-sort-header-recently-cleared-ascending {
  from {
    transform: translateY(0);
    opacity: 1;
  }
  to {
    transform: translateY(-25%);
    opacity: 0;
  }
}
@keyframes _mat-sort-header-recently-cleared-descending {
  from {
    transform: translateY(0) rotate(180deg);
    opacity: 1;
  }
  to {
    transform: translateY(25%) rotate(180deg);
    opacity: 0;
  }
}
.mat-sort-header-arrow {
  height: 12px;
  width: 12px;
  position: relative;
  transition: transform 225ms cubic-bezier(0.4, 0, 0.2, 1), opacity 225ms cubic-bezier(0.4, 0, 0.2, 1);
  opacity: 0;
  overflow: visible;
  color: var(--%NS%mat-sort-arrow-color, var(--%NS%mat-sys-on-surface));
}
.mat-sort-header.cdk-keyboard-focused .mat-sort-header-arrow, .mat-sort-header.cdk-program-focused .mat-sort-header-arrow, .mat-sort-header:hover .mat-sort-header-arrow {
  opacity: 0.54;
}
.mat-sort-header .mat-sort-header-sorted .mat-sort-header-arrow {
  opacity: 1;
}
.mat-sort-header-descending .mat-sort-header-arrow {
  transform: rotate(180deg);
}
.mat-sort-header-recently-cleared-ascending .mat-sort-header-arrow {
  transform: translateY(-25%);
}
.mat-sort-header-recently-cleared-ascending .mat-sort-header-arrow {
  transition: none;
  animation: _mat-sort-header-recently-cleared-ascending 225ms cubic-bezier(0.4, 0, 0.2, 1) forwards;
}
.mat-sort-header-recently-cleared-descending .mat-sort-header-arrow {
  transition: none;
  animation: _mat-sort-header-recently-cleared-descending 225ms cubic-bezier(0.4, 0, 0.2, 1) forwards;
}
.mat-sort-header-animations-disabled .mat-sort-header-arrow {
  transition-duration: 0ms;
  animation-duration: 0ms;
}
.mat-sort-header-arrow > svg, .mat-sort-header-arrow [matSortHeaderIcon] {
  width: 24px;
  height: 24px;
  fill: currentColor;
  position: absolute;
  top: 50%;
  left: 50%;
  margin: -12px 0 0 -12px;
  transform: translateZ(0);
}
.mat-sort-header-arrow, [dir=rtl] .mat-sort-header-position-before .mat-sort-header-arrow {
  margin: 0 0 0 6px;
}
.mat-sort-header-position-before .mat-sort-header-arrow, [dir=rtl] .mat-sort-header-arrow {
  margin: 0 6px 0 0;
}
`],encapsulation:2})})()}return n})();var On=(()=>{class n{static ɵfac=function(t){return new(t||n)};static ɵmod=Fe({type:n});static ɵinj=Te({imports:[Ya]})}return n})();export{Xt as a,en as c,on as d,pt as f,tn as h,Tn as i,ln as l,sn as m,Jt as n,Zt as o,rn as p,On as r,an as s,Gt as t,nn as u};