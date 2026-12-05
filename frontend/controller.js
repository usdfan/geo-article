(function () {
    'use strict';

    LS.page.registerModule({
        css: 'module.css',

        init: function (page) {
            var self = this;
            var ver = String(self.__moduleVersion || '1.0.0');
            if (window.LS && LS.ui && typeof LS.ui.loadingHtml === 'function') {
                page.el.innerHTML = LS.ui.loadingHtml();
            }

            var ensureCore = window.UsdfanGeoArticle
                ? Promise.resolve()
                : LS.utils.loadJS(self.__moduleCdnUrl + '/module.js?v=' + encodeURIComponent(ver));

            return ensureCore.then(function () {
                page._geoApp = window.UsdfanGeoArticle.launch({
                    action: self.__moduleUrl + '/',
                    asset: self.__moduleCdnUrl + '/',
                    version: ver,
                    container: page.el,
                    mobile: true
                });
                return page._geoApp.ready;
            });
        },

        onDestroy: function (page) {
            if (page && page._geoApp && typeof page._geoApp.leave === 'function') {
                page._geoApp.leave();
                page._geoApp = null;
            }
        }
    });
}());
