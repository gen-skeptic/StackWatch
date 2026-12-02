/* Prototype-only enhancement. The prototype works without it.
   Lets a reviewer preview the three theme choices with ?theme=auto|mocha|latte.
   The product itself saves the choice in a cookie and renders data-theme on the server. */
(function () {
  var root = document.documentElement;
  var allowed = { mocha: true, latte: true, auto: true };
  var chosen = null;
  try {
    var m = /[?&]theme=(auto|mocha|latte)\b/.exec(window.location.search);
    if (m) {
      chosen = m[1];
      window.sessionStorage.setItem("sw-proto-theme", chosen);
    } else {
      chosen = window.sessionStorage.getItem("sw-proto-theme");
    }
  } catch (err) {
    /* storage can be blocked; the page then follows the device setting */
  }
  if (chosen && allowed[chosen]) {
    if (chosen === "auto") {
      root.removeAttribute("data-theme");
    } else {
      root.setAttribute("data-theme", chosen);
    }
  }
})();
