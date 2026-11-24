//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================
package tb_pzcorebus_proxy_pkg;
  localparam  int CSR_DATA_WIDTH  = 32;
  localparam  int MEM_DATA_WIDTH  = 256;

  typedef bit [63:0]                  tb_pzcorebus_proxy_address;
  typedef bit [CSR_DATA_WIDTH-1:0]    tb_pzcorebus_csr_data;
  typedef bit [CSR_DATA_WIDTH/8-1:0]  tb_pzcorebus_csr_byte_enable;
  typedef bit [MEM_DATA_WIDTH-1:0]    tb_pzcorebus_mem_data;
  typedef bit [MEM_DATA_WIDTH/8-1:0]  tb_pzcorebus_mem_byte_enable;

//--------------------------------------------------------------
//  Master proxy
//--------------------------------------------------------------
  virtual class tb_pzcorebus_csr_master_proxy;
    pure virtual task cfg_write(
      tb_pzcorebus_proxy_address    address,
      tb_pzcorebus_csr_data         data,
      tb_pzcorebus_csr_byte_enable  byte_enable = '1
    );

    pure virtual task cfg_read(
      input int                         id,
      input tb_pzcorebus_proxy_address  address,
      ref   tb_pzcorebus_csr_data       data
    );
  endclass

  virtual class tb_pzcorebus_mem_master_proxy;
    pure virtual task mem_write(
      input     tb_pzcorebus_proxy_address    address,
      const ref tb_pzcorebus_mem_data         data[$],
      const ref tb_pzcorebus_mem_byte_enable  byte_enable[$]
    );

    pure virtual task mem_write_non_posted(
      input     int                           id,
      input     tb_pzcorebus_proxy_address    address,
      const ref tb_pzcorebus_mem_data         data[$],
      const ref tb_pzcorebus_mem_byte_enable  byte_enable[$]
    );

    pure virtual task send_mem_write_non_posted_request(
      input     int                           id,
      input     tb_pzcorebus_proxy_address    address,
      const ref tb_pzcorebus_mem_data         data[$],
      const ref tb_pzcorebus_mem_byte_enable  byte_enable[$]
    );

    pure virtual task mem_single_write(
      input tb_pzcorebus_proxy_address  address,
      input bit [31:0]                  data
    );

    pure virtual task mem_read(
      input int                         id,
      input tb_pzcorebus_proxy_address  address,
      input int                         burst_length,
      ref   tb_pzcorebus_mem_data       data[$]
    );

    pure virtual task send_mem_read_command(
      int                         id,
      tb_pzcorebus_proxy_address  address,
      int                         burst_length
    );

    pure virtual task mem_single_read(
      input int                         id,
      input tb_pzcorebus_proxy_address  address,
      ref   bit [31:0]                  data
    );

    pure virtual task atomic_posted(
      tb_pzcorebus_proxy_address  address,
      int                         command,
      tb_pzcorebus_mem_data       data
    );

    pure virtual task atomic_non_posted(
      input int                         id,
      input tb_pzcorebus_proxy_address  address,
      input int                         command,
      input tb_pzcorebus_mem_data       data,
      ref   tb_pzcorebus_mem_data       result
    );

    pure virtual task send_atomic_non_posted_request(
      input int                         id,
      input tb_pzcorebus_proxy_address  address,
      input int                         command,
      input tb_pzcorebus_mem_data       data
    );

    pure virtual task message_posted(
      tb_pzcorebus_proxy_address  address,
      int                         message_code
    );

    pure virtual task message_non_posted(
      int                         id,
      tb_pzcorebus_proxy_address  address,
      int                         message_code
    );
  endclass

//--------------------------------------------------------------
//  Slave proxy
//--------------------------------------------------------------
  virtual class tb_pzcorebus_csr_slave_proxy;
    pure virtual function void set_max_non_posted_requests(int requests);
    pure virtual function void set_start_delay(int delay);
    pure virtual function void set_random_response(bit value);
    pure virtual function void set_default_value(pztb_pkg::pztb_mem_init default_value);

    pure virtual function void put(
      tb_pzcorebus_proxy_address    address_or_pointer,
      tb_pzcorebus_csr_data         data,
      tb_pzcorebus_csr_byte_enable  byte_enable = '1,
      bit                           is_pointer  = '0
    );

    pure virtual function tb_pzcorebus_csr_data get(
      tb_pzcorebus_proxy_address  address_or_pointer,
      bit                         is_pointer  = '0
    );
  endclass

  virtual class tb_pzcorebus_mem_slave_proxy;
    pure virtual function void set_max_non_posted_requests(int requests);
    pure virtual function void set_start_delay(int delay);
    pure virtual function void set_random_response(bit value);
    pure virtual function void set_default_value(pztb_pkg::pztb_mem_init default_value);

    pure virtual function void put(
      tb_pzcorebus_proxy_address    address_or_pointer,
      tb_pzcorebus_mem_data         data,
      tb_pzcorebus_mem_byte_enable  byte_enable = '1,
      bit                           is_pointer  = '0
    );

    pure virtual function tb_pzcorebus_mem_data get(
      tb_pzcorebus_proxy_address  address_or_pointer,
      bit                         is_pointer  = '0
    );

    pure virtual function void load(
      string                      filename,
      tb_pzcorebus_proxy_address  base  = '0
    );
  endclass

//--------------------------------------------------------------
//  Proxy implementation
//  VIF is the virtual interface type of the BFM to be accessed.
//--------------------------------------------------------------
  class tb_pzcorebus_csr_master_proxy_impl #(
    type  VIF
  ) extends tb_pzcorebus_csr_master_proxy;
    VIF bfm;

    function new(VIF bfm);
      this.bfm  = bfm;
    endfunction

    virtual task cfg_write(
      tb_pzcorebus_proxy_address    address,
      tb_pzcorebus_csr_data         data,
      tb_pzcorebus_csr_byte_enable  byte_enable = '1
    );
      bfm.cfg_write(address, data, byte_enable);
    endtask

    virtual task cfg_read(
      input int                         id,
      input tb_pzcorebus_proxy_address  address,
      ref   tb_pzcorebus_csr_data       data
    );
      bfm.cfg_read(id, address, data);
    endtask
  endclass

  class tb_pzcorebus_mem_master_proxy_impl #(
    type  VIF
  ) extends tb_pzcorebus_mem_master_proxy;
    VIF bfm;

    function new(VIF bfm);
      this.bfm  = bfm;
    endfunction

    virtual task mem_write(
      input     tb_pzcorebus_proxy_address    address,
      const ref tb_pzcorebus_mem_data         data[$],
      const ref tb_pzcorebus_mem_byte_enable  byte_enable[$]
    );
      bfm.mem_write(address, data, byte_enable);
    endtask

    virtual task mem_write_non_posted(
      input     int                           id,
      input     tb_pzcorebus_proxy_address    address,
      const ref tb_pzcorebus_mem_data         data[$],
      const ref tb_pzcorebus_mem_byte_enable  byte_enable[$]
    );
      bfm.mem_write_non_posted(id, address, data, byte_enable);
    endtask

    virtual task send_mem_write_non_posted_request(
      input     int                           id,
      input     tb_pzcorebus_proxy_address    address,
      const ref tb_pzcorebus_mem_data         data[$],
      const ref tb_pzcorebus_mem_byte_enable  byte_enable[$]
    );
      bfm.send_mem_write_non_posted_request(id, address, data, byte_enable);
    endtask

    virtual task mem_single_write(
      input tb_pzcorebus_proxy_address  address,
      input bit [31:0]                  data
    );
      bfm.mem_single_write(address, data);
    endtask

    virtual task mem_read(
      input int                         id,
      input tb_pzcorebus_proxy_address  address,
      input int                         burst_length,
      ref   tb_pzcorebus_mem_data       data[$]
    );
      bfm.mem_read(id, address, burst_length, data);
    endtask

    virtual task send_mem_read_command(
      int                         id,
      tb_pzcorebus_proxy_address  address,
      int                         burst_length
    );
      bfm.send_mem_read_command(id, address, burst_length);
    endtask

    virtual task mem_single_read(
      input int                         id,
      input tb_pzcorebus_proxy_address  address,
      ref   bit [31:0]                  data
    );
      bfm.mem_single_read(id, address, data);
    endtask

    virtual task atomic_posted(
      tb_pzcorebus_proxy_address  address,
      int                         command,
      tb_pzcorebus_mem_data       data
    );
      bfm.atomic_posted(address, command, data);
    endtask

    virtual task atomic_non_posted(
      input int                         id,
      input tb_pzcorebus_proxy_address  address,
      input int                         command,
      input tb_pzcorebus_mem_data       data,
      ref   tb_pzcorebus_mem_data       result
    );
      bfm.atomic_non_posted(id, address, command, data, result);
    endtask

    virtual task send_atomic_non_posted_request(
      input int                         id,
      input tb_pzcorebus_proxy_address  address,
      input int                         command,
      input tb_pzcorebus_mem_data       data
    );
      bfm.send_atomic_non_posted_request(id, address, command, data);
    endtask

    virtual task message_posted(
      tb_pzcorebus_proxy_address  address,
      int                         message_code
    );
      bfm.message_posted(address, message_code);
    endtask

    virtual task message_non_posted(
      int                         id,
      tb_pzcorebus_proxy_address  address,
      int                         message_code
    );
      bfm.message_non_posted(id, address, message_code);
    endtask
  endclass

  //  Accesses the RAM of the slave BFM with the proxy data width.
  //  When the bus is wider than the proxy data width,
  //  the lane of the bus word selected by the address is accessed.
  class tb_pzcorebus_slave_proxy_accessor #(
    type  VIF,
    int   DATA_WIDTH,
    int   PROXY_DATA_WIDTH
  );
    localparam  int BYTE_WIDTH        = DATA_WIDTH / 8;
    localparam  int PROXY_BYTE_WIDTH  = PROXY_DATA_WIDTH / 8;
    localparam  int LANES             = (BYTE_WIDTH > PROXY_BYTE_WIDTH) ? BYTE_WIDTH / PROXY_BYTE_WIDTH : 1;

    typedef bit [DATA_WIDTH-1:0]        tb_bus_data;
    typedef bit [BYTE_WIDTH-1:0]        tb_bus_byte_enable;
    typedef bit [PROXY_DATA_WIDTH-1:0]  tb_proxy_data;
    typedef bit [PROXY_BYTE_WIDTH-1:0]  tb_proxy_byte_enable;

    static function int get_lane(
      tb_pzcorebus_proxy_address  address_or_pointer,
      bit                         is_pointer
    );
      if (LANES == 1) begin
        return 0;
      end
      else if (is_pointer) begin
        $error(
          "pointer access via the proxy is not supported for buses wider than %0d bits",
          PROXY_DATA_WIDTH
        );
        return 0;
      end
      else begin
        return (address_or_pointer % BYTE_WIDTH) / PROXY_BYTE_WIDTH;
      end
    endfunction

    static function void put(
      VIF                         bfm,
      tb_pzcorebus_proxy_address  address_or_pointer,
      tb_proxy_data               data,
      tb_proxy_byte_enable        byte_enable,
      bit                         is_pointer
    );
      int                 lane;
      tb_bus_data         bus_data;
      tb_bus_byte_enable  bus_byte_enable;

      lane            = get_lane(address_or_pointer, is_pointer);
      bus_data        = tb_bus_data'(data) << (PROXY_DATA_WIDTH * lane);
      bus_byte_enable = tb_bus_byte_enable'(byte_enable) << (PROXY_BYTE_WIDTH * lane);
      bfm.put(address_or_pointer, bus_data, bus_byte_enable, is_pointer);
    endfunction

    static function tb_proxy_data get(
      VIF                         bfm,
      tb_pzcorebus_proxy_address  address_or_pointer,
      bit                         is_pointer
    );
      int         lane;
      tb_bus_data bus_data;

      lane      = get_lane(address_or_pointer, is_pointer);
      bus_data  = bfm.get(address_or_pointer, is_pointer);
      return tb_proxy_data'(bus_data >> (PROXY_DATA_WIDTH * lane));
    endfunction
  endclass

  class tb_pzcorebus_csr_slave_proxy_impl #(
    type  VIF,
    int   DATA_WIDTH
  ) extends tb_pzcorebus_csr_slave_proxy;
    typedef tb_pzcorebus_slave_proxy_accessor #(VIF, DATA_WIDTH, CSR_DATA_WIDTH)  tb_accessor;

    VIF bfm;

    function new(VIF bfm);
      this.bfm  = bfm;
    endfunction

    virtual function void set_max_non_posted_requests(int requests);
      bfm.set_max_non_posted_requests(requests);
    endfunction

    virtual function void set_start_delay(int delay);
      bfm.set_start_delay(delay);
    endfunction

    virtual function void set_random_response(bit value);
      bfm.set_random_response(value);
    endfunction

    virtual function void set_default_value(pztb_pkg::pztb_mem_init default_value);
      bfm.set_default_value(default_value);
    endfunction

    virtual function void put(
      tb_pzcorebus_proxy_address    address_or_pointer,
      tb_pzcorebus_csr_data         data,
      tb_pzcorebus_csr_byte_enable  byte_enable = '1,
      bit                           is_pointer  = '0
    );
      tb_accessor::put(bfm, address_or_pointer, data, byte_enable, is_pointer);
    endfunction

    virtual function tb_pzcorebus_csr_data get(
      tb_pzcorebus_proxy_address  address_or_pointer,
      bit                         is_pointer  = '0
    );
      return tb_accessor::get(bfm, address_or_pointer, is_pointer);
    endfunction
  endclass

  class tb_pzcorebus_mem_slave_proxy_impl #(
    type  VIF,
    int   DATA_WIDTH
  ) extends tb_pzcorebus_mem_slave_proxy;
    typedef tb_pzcorebus_slave_proxy_accessor #(VIF, DATA_WIDTH, MEM_DATA_WIDTH)  tb_accessor;

    VIF bfm;

    function new(VIF bfm);
      this.bfm  = bfm;
    endfunction

    virtual function void set_max_non_posted_requests(int requests);
      bfm.set_max_non_posted_requests(requests);
    endfunction

    virtual function void set_start_delay(int delay);
      bfm.set_start_delay(delay);
    endfunction

    virtual function void set_random_response(bit value);
      bfm.set_random_response(value);
    endfunction

    virtual function void set_default_value(pztb_pkg::pztb_mem_init default_value);
      bfm.set_default_value(default_value);
    endfunction

    virtual function void put(
      tb_pzcorebus_proxy_address    address_or_pointer,
      tb_pzcorebus_mem_data         data,
      tb_pzcorebus_mem_byte_enable  byte_enable = '1,
      bit                           is_pointer  = '0
    );
      tb_accessor::put(bfm, address_or_pointer, data, byte_enable, is_pointer);
    endfunction

    virtual function tb_pzcorebus_mem_data get(
      tb_pzcorebus_proxy_address  address_or_pointer,
      bit                         is_pointer  = '0
    );
      return tb_accessor::get(bfm, address_or_pointer, is_pointer);
    endfunction

    virtual function void load(
      string                      filename,
      tb_pzcorebus_proxy_address  base  = '0
    );
      bfm.load(filename, base);
    endfunction
  endclass

//--------------------------------------------------------------
//  Registry
//--------------------------------------------------------------
  tb_pzcorebus_csr_master_proxy csr_master_proxies[string][int];
  tb_pzcorebus_mem_master_proxy mem_master_proxies[string][int];
  tb_pzcorebus_csr_slave_proxy  csr_slave_proxies[string][int];
  tb_pzcorebus_mem_slave_proxy  mem_slave_proxies[string][int];

  function automatic void register_csr_master_proxy(
    string                        path,
    int                           port,
    tb_pzcorebus_csr_master_proxy proxy
  );
    if (csr_master_proxies.exists(path) && csr_master_proxies[path].exists(port)) begin
      $fatal(1, "csr master proxy is already registered: %s[%0d]", path, port);
    end
    csr_master_proxies[path][port]  = proxy;
  endfunction

  function automatic void register_mem_master_proxy(
    string                        path,
    int                           port,
    tb_pzcorebus_mem_master_proxy proxy
  );
    if (mem_master_proxies.exists(path) && mem_master_proxies[path].exists(port)) begin
      $fatal(1, "mem master proxy is already registered: %s[%0d]", path, port);
    end
    mem_master_proxies[path][port]  = proxy;
  endfunction

  function automatic void register_csr_slave_proxy(
    string                        path,
    int                           port,
    tb_pzcorebus_csr_slave_proxy  proxy
  );
    if (csr_slave_proxies.exists(path) && csr_slave_proxies[path].exists(port)) begin
      $fatal(1, "csr slave proxy is already registered: %s[%0d]", path, port);
    end
    csr_slave_proxies[path][port] = proxy;
  endfunction

  function automatic void register_mem_slave_proxy(
    string                        path,
    int                           port,
    tb_pzcorebus_mem_slave_proxy  proxy
  );
    if (mem_slave_proxies.exists(path) && mem_slave_proxies[path].exists(port)) begin
      $fatal(1, "mem slave proxy is already registered: %s[%0d]", path, port);
    end
    mem_slave_proxies[path][port] = proxy;
  endfunction

  function automatic tb_pzcorebus_csr_master_proxy get_csr_master_proxy(
    string  path,
    int     port  = 0
  );
    if (!(csr_master_proxies.exists(path) && csr_master_proxies[path].exists(port))) begin
      $fatal(1, "csr master proxy is not registered: %s[%0d]", path, port);
    end
    return csr_master_proxies[path][port];
  endfunction

  function automatic tb_pzcorebus_mem_master_proxy get_mem_master_proxy(
    string  path,
    int     port  = 0
  );
    if (!(mem_master_proxies.exists(path) && mem_master_proxies[path].exists(port))) begin
      $fatal(1, "mem master proxy is not registered: %s[%0d]", path, port);
    end
    return mem_master_proxies[path][port];
  endfunction

  function automatic tb_pzcorebus_csr_slave_proxy get_csr_slave_proxy(
    string  path,
    int     port  = 0
  );
    if (!(csr_slave_proxies.exists(path) && csr_slave_proxies[path].exists(port))) begin
      $fatal(1, "csr slave proxy is not registered: %s[%0d]", path, port);
    end
    return csr_slave_proxies[path][port];
  endfunction

  function automatic tb_pzcorebus_mem_slave_proxy get_mem_slave_proxy(
    string  path,
    int     port  = 0
  );
    if (!(mem_slave_proxies.exists(path) && mem_slave_proxies[path].exists(port))) begin
      $fatal(1, "mem slave proxy is not registered: %s[%0d]", path, port);
    end
    return mem_slave_proxies[path][port];
  endfunction
endpackage
